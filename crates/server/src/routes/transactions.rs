//! Transactions and their legs. One leg is income or spending on one account; two legs are a transfer between
//! two of the household's accounts, in one currency, summing to zero.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::AppState;
use crate::auth::Session;
use crate::error::{ApiError, ApiResult, Problem};
use crate::validate;

mod legs;
#[macro_use]
mod page;
mod sums;
use legs::{LegStatus, attach_legs, check_legs};
use page::Cursor;
use sums::CurrencySum;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_transactions, create_transaction))
        .routes(routes!(update_transaction))
}

const DEFAULT_LIMIT: i64 = 100;

macro_rules! columns {
    ($t:literal) => {
        concat!(
            $t,
            "id, ",
            $t,
            "date, ",
            $t,
            "description, ",
            $t,
            "payee_id, ",
            $t,
            "payee_set_by, ",
            $t,
            "category_id, ",
            $t,
            "category_set_by, ",
            $t,
            "rule_id, ",
            $t,
            "created_at"
        )
    };
}
const MAX_LIMIT: i64 = 1000;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewLeg {
    account_id: Uuid,
    /// Signed minor units in the account's currency: negative is money leaving the account.
    amount_minor: i64,
    /// The bank's date for this leg; the transaction's date when absent.
    posted_on: Option<Date>,
    #[serde(default)]
    statement_text: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewTransaction {
    date: Date,
    description: String,
    payee_id: Option<Uuid>,
    category_id: Option<Uuid>,
    /// One leg, or two for a transfer.
    legs: Vec<NewLeg>,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Leg {
    id: Uuid,
    #[serde(skip)]
    transaction_id: Uuid,
    account_id: Uuid,
    amount_minor: i64,
    currency: String,
    posted_on: Date,
    statement_text: String,
    /// The deduplication key of an imported leg.
    external_id: Option<String>,
    import_batch_id: Option<Uuid>,
    /// The account's balance after this movement, as the bank printed it on the statement.
    bank_balance_minor: Option<i64>,
    /// The bank's own reference for the movement.
    bank_reference: Option<String>,
    /// The bank's own code for the kind of movement, as printed.
    bank_type_code: Option<String>,
    /// The amount in the currency it was made in, when the bank prints it (a card purchase abroad).
    original_amount_minor: Option<i64>,
    original_currency: Option<String>,
    /// `pending` while only the bank's purchase alert vouches for it; `booked` once a statement or file does.
    status: LegStatus,
    /// When the bank authorized it, as its purchase alert said.
    #[serde(with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    authorized_at: Option<time::OffsetDateTime>,
    /// Pending, though a statement of the account imported since should have booked it: worth a look (the amount
    /// changed, or the purchase was undone).
    not_on_statement: bool,
}

/// Who set a category or a payee.
#[derive(Clone, Copy, Debug, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum SetBy {
    /// A rule; applying the rules again may change it.
    Rule,
    /// A person; rules never change it.
    Manual,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Transaction {
    id: Uuid,
    date: Date,
    description: String,
    payee_id: Option<Uuid>,
    payee_set_by: Option<SetBy>,
    category_id: Option<Uuid>,
    category_set_by: Option<SetBy>,
    /// The rule that set the category or payee, while it exists.
    rule_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[sqlx(skip)]
    legs: Vec<Leg>,
}

#[derive(Serialize, ToSchema)]
pub struct Transactions {
    items: Vec<Transaction>,
    /// How many transactions match the filters, across every page.
    total: i64,
    /// Present while more transactions follow this page: pass it as `cursor` to get them.
    next_cursor: Option<String>,
    /// What every matching transaction adds up to, across every page, one entry per currency: spending counts
    /// below zero, income and refunds above. Money moved between the household's own accounts adds nothing, as in
    /// `/api/v1/summary`: neither a transfer (two legs, in one currency or across two) nor a one-leg transaction in a
    /// transfer category, so the `sums` of a list of transfers are empty.
    sums: Vec<CurrencySum>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Filter {
    /// Only transactions with a leg on this account.
    account_id: Option<Uuid>,
    /// Only transactions in this category.
    category_id: Option<Uuid>,
    /// Only transactions with this payee.
    payee_id: Option<Uuid>,
    /// First date included.
    from: Option<Date>,
    /// Last date included.
    to: Option<Date>,
    /// Only transactions without a category.
    #[serde(default)]
    uncategorized: bool,
    /// Only transfers: transactions with two legs.
    #[serde(default)]
    transfers: bool,
    /// Only transactions whose description contains this text, upper or lower case alike.
    q: Option<String>,
    /// At most this many, newest first (default 100, at most 1000).
    limit: Option<i64>,
    /// The `next_cursor` of the previous page, with the same filters: the transactions that follow it.
    cursor: Option<String>,
}

/// The household's transactions, newest first, a page at a time.
///
/// Besides the page, the answer counts every match (`total`) and adds up their money per currency (`sums`), so how
/// much a category, a payee or a period comes to needs no paging.
#[utoipa::path(get, path = "/api/v1/transactions", tag = "transactions", params(Filter),
    responses(
        (status = OK, description = "A page of transactions with their legs, how many match, what they add up to, and where the next page starts", body = Transactions),
        (status = UNAUTHORIZED, description = "No valid session", body = Problem),
        (status = UNPROCESSABLE_ENTITY, description = "A filter or the cursor is not valid", body = Problem)))]
async fn list_transactions(
    State(state): State<AppState>,
    session: Session,
    Query(filter): Query<Filter>,
) -> ApiResult<Json<Transactions>> {
    let limit = validate::limit(filter.limit.unwrap_or(DEFAULT_LIMIT), MAX_LIMIT)?;
    let text = validate::search(filter.q.as_deref())?;
    let after = filter.cursor.as_deref().map(Cursor::decode).transpose()?;
    let total: i64 = bind_filter!(
        sqlx::query_scalar(concat!("select count(*)", matching!())),
        session.household_id,
        filter,
        text
    )
    .fetch_one(&state.db)
    .await?;
    let sums = sums::sums(&state.db, session.household_id, &filter, text).await?;
    // One row past the page says whether another page follows.
    let mut items: Vec<Transaction> = bind_filter!(
        sqlx::query_as(concat!(
            "select ",
            columns!("t."),
            matching!(),
            "
           and ($10::date is null or t.date < $10
                or (t.date = $10 and (t.created_at < $11 or (t.created_at = $11 and t.id > $12))))
         order by t.date desc, t.created_at desc, t.id limit $13"
        )),
        session.household_id,
        filter,
        text
    )
    .bind(after.as_ref().map(|c| c.date))
    .bind(after.as_ref().map(|c| c.created_at))
    .bind(after.as_ref().map(|c| c.id))
    .bind(limit + 1)
    .fetch_all(&state.db)
    .await?;
    let next_cursor = page::cut(&mut items, limit);
    attach_legs(&state.db, session.household_id, &mut items).await?;
    Ok(Json(Transactions {
        items,
        total,
        next_cursor,
        sums,
    }))
}

/// Records a transaction: one leg, or a transfer of two legs on different accounts that sum to zero.
#[utoipa::path(post, path = "/api/v1/transactions", tag = "transactions", request_body = NewTransaction,
    responses(
        (status = CREATED, description = "The new transaction", body = Transaction),
        (status = UNAUTHORIZED, description = "No valid session", body = Problem),
        (status = UNPROCESSABLE_ENTITY, description = "The legs or a reference are not valid", body = Problem)))]
async fn create_transaction(
    State(state): State<AppState>,
    session: Session,
    Json(body): Json<NewTransaction>,
) -> ApiResult<(StatusCode, Json<Transaction>)> {
    let description = validate::text("description", &body.description, 1000)?;
    let currencies = check_legs(&state.db, session.household_id, &body.legs).await?;
    let mut tx = state.db.begin().await?;
    let (id,): (Uuid,) = sqlx::query_as(
        "insert into transactions (household_id, date, description, payee_id, payee_set_by, category_id,
                                   category_set_by)
         values ($1, $2, $3, $4, case when $4::uuid is null then null else 'manual' end, $5,
                 case when $5::uuid is null then null else 'manual' end) returning id",
    )
    .bind(session.household_id)
    .bind(body.date)
    .bind(&description)
    .bind(body.payee_id)
    .bind(body.category_id)
    .fetch_one(&mut *tx)
    .await?;
    for (leg, currency) in body.legs.iter().zip(currencies) {
        sqlx::query(
            "insert into legs (transaction_id, household_id, account_id, amount_minor, currency, posted_on,
                               statement_text)
             values ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(session.household_id)
        .bind(leg.account_id)
        .bind(leg.amount_minor)
        .bind(currency)
        .bind(leg.posted_on.unwrap_or(body.date))
        .bind(leg.statement_text.trim())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    let mut created: Vec<Transaction> = sqlx::query_as(concat!(
        "select ",
        columns!(""),
        " from transactions where id = $1"
    ))
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    attach_legs(&state.db, session.household_id, &mut created).await?;
    let created = created
        .pop()
        .ok_or_else(|| ApiError::Internal("transaction vanished".to_owned()))?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// The fields to change; the others stay. What a person sets here, rules never change.
#[allow(
    clippy::option_option,
    reason = "absent, null and a value mean three things in a patch"
)]
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TransactionUpdate {
    /// A category; `null` leaves the transaction without one, and rules may sort it again.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Uuid>)]
    category_id: Option<Option<Uuid>>,
    /// A payee; `null` leaves the transaction without one, and rules may name it again.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Uuid>)]
    payee_id: Option<Option<Uuid>>,
}

/// A field that is present, even as `null`.
#[allow(
    clippy::option_option,
    reason = "absent, null and a value mean three things in a patch"
)]
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Sets a transaction's category or payee by hand.
#[utoipa::path(patch, path = "/api/v1/transactions/{transaction_id}", tag = "transactions",
    request_body = TransactionUpdate,
    params(("transaction_id" = Uuid, Path, description = "The transaction")),
    responses(
        (status = OK, description = "The transaction as it is now", body = Transaction),
        (status = UNAUTHORIZED, description = "No valid session", body = Problem),
        (status = NOT_FOUND, description = "No such transaction", body = Problem),
        (status = UNPROCESSABLE_ENTITY, description = "The category or payee does not exist", body = Problem)))]
async fn update_transaction(
    State(state): State<AppState>,
    session: Session,
    Path(transaction_id): Path<Uuid>,
    Json(body): Json<TransactionUpdate>,
) -> ApiResult<Json<Transaction>> {
    let mut tx = state.db.begin().await?;
    let updated = sqlx::query(
        "update transactions set
             category_id = case when $3 then $4 else category_id end,
             category_set_by = case when $3 then case when $4::uuid is null then null else 'manual' end
                                    else category_set_by end,
             payee_id = case when $5 then $6 else payee_id end,
             payee_set_by = case when $5 then case when $6::uuid is null then null else 'manual' end
                                 else payee_set_by end
         where id = $1 and household_id = $2",
    )
    .bind(transaction_id)
    .bind(session.household_id)
    .bind(body.category_id.is_some())
    .bind(body.category_id.flatten())
    .bind(body.payee_id.is_some())
    .bind(body.payee_id.flatten())
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    // The rule is kept only while it still set something.
    sqlx::query(
        "update transactions set rule_id = null
         where id = $1 and category_set_by is distinct from 'rule' and payee_set_by is distinct from 'rule'",
    )
    .bind(transaction_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut items: Vec<Transaction> = sqlx::query_as(concat!(
        "select ",
        columns!(""),
        " from transactions where id = $1"
    ))
    .bind(transaction_id)
    .fetch_all(&state.db)
    .await?;
    attach_legs(&state.db, session.household_id, &mut items).await?;
    items
        .pop()
        .map(Json)
        .ok_or_else(|| ApiError::Internal("transaction vanished".to_owned()))
}
