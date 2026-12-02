//! What a card statement says besides its movements (cut date, payments due, balances), kept once per account and
//! cut date by the import that read it, or by a re-read of a kept file. A later file never overwrites a statement:
//! when it prints something else, that counts as a conflict and the stored one stays.

use coinroost_normalizer::{Amount, Statement};
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::Date;
use utoipa::ToSchema;
use uuid::Uuid;

use super::parse_date;
use crate::error::{ApiError, ApiResult};

/// One card statement as the bank printed it: what is owed is positive, a credit in the holder's favour negative.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct CardStatement {
    /// The day the statement was cut.
    cut_on: Date,
    /// The bank's number for it.
    number: Option<String>,
    /// The minimum payment, in minor units of `currency`, and the day it is due.
    minimum_minor: Option<i64>,
    minimum_due_on: Option<Date>,
    /// The payment that clears the statement, and the day it is due.
    cash_minor: Option<i64>,
    cash_due_on: Option<Date>,
    previous_balance_minor: Option<i64>,
    /// The balance on the cut date.
    closing_balance_minor: Option<i64>,
    currency: String,
    #[serde(skip)]
    pub(crate) account_id: Uuid,
}

/// The columns of a `card_statements` row, in the order `CardStatement` reads them.
macro_rules! columns {
    () => {
        "cut_on, number, minimum_minor, minimum_due_on, cash_minor, cash_due_on, previous_balance_minor,
         closing_balance_minor, currency, account_id"
    };
}

/// What keeping a file's statement did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Added,
    /// The account had it already, the same.
    Same,
    /// The account had it already, and the file prints something else: the stored one stays.
    Differs,
}

/// The account, the import and the currency a statement is kept under.
pub(super) struct Owner<'a> {
    pub household_id: Uuid,
    pub account_id: Uuid,
    pub batch_id: Uuid,
    pub currency: &'a str,
}

impl Owner<'_> {
    pub fn new(household_id: Uuid, target: &super::Target, batch_id: Uuid) -> Owner<'_> {
        Owner {
            household_id,
            account_id: target.account_id,
            batch_id,
            currency: &target.currency,
        }
    }
}

/// Keeps the file's statement, when it has one, unless the account has one with that cut date.
pub(super) async fn keep(
    tx: &mut PgConnection,
    owner: &Owner<'_>,
    statement: Option<&Statement>,
) -> ApiResult<Option<Kept>> {
    let Some(statement) = statement else {
        return Ok(None);
    };
    let date = |d: &Option<String>| d.as_deref().map(parse_date).transpose();
    let minor = |a: Option<Amount>| a.map(Amount::minor_units);
    let (added, differs): (i64, i64) = sqlx::query_as(
        "with new as (
             insert into card_statements (household_id, account_id, import_batch_id, currency, cut_on, number,
                                          minimum_minor, minimum_due_on, cash_minor, cash_due_on,
                                          previous_balance_minor, closing_balance_minor)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             on conflict (account_id, cut_on) do nothing returning id
         )
         select (select count(*) from new),
                (select count(*) from card_statements s where s.account_id = $2 and s.cut_on = $5
                   and (s.number, s.minimum_minor, s.minimum_due_on, s.cash_minor, s.cash_due_on,
                        s.previous_balance_minor, s.closing_balance_minor)
                       is distinct from ($6::text, $7::bigint, $8::date, $9::bigint, $10::date, $11::bigint,
                                         $12::bigint))",
    )
    .bind(owner.household_id)
    .bind(owner.account_id)
    .bind(owner.batch_id)
    .bind(owner.currency)
    .bind(parse_date(&statement.cut_date)?)
    .bind(&statement.number)
    .bind(minor(statement.minimum))
    .bind(date(&statement.minimum_due)?)
    .bind(minor(statement.cash))
    .bind(date(&statement.cash_due)?)
    .bind(minor(statement.previous_balance))
    .bind(minor(statement.closing_balance))
    .fetch_one(tx)
    .await?;
    Ok(Some(match (added, differs) {
        (1, _) => Kept::Added,
        (_, 0) => Kept::Same,
        _ => Kept::Differs,
    }))
}

/// The account's statements, newest first; not found when the household has no such account.
pub async fn of_account(db: &PgPool, household_id: Uuid, account_id: Uuid) -> ApiResult<Vec<CardStatement>> {
    let (exists,): (bool,) =
        sqlx::query_as("select exists (select 1 from accounts where id = $1 and household_id = $2)")
            .bind(account_id)
            .bind(household_id)
            .fetch_one(db)
            .await?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    Ok(sqlx::query_as(concat!(
        "select ",
        columns!(),
        " from card_statements where account_id = $1 order by cut_on desc"
    ))
    .bind(account_id)
    .fetch_all(db)
    .await?)
}

/// The latest statement of each of the household's accounts that has one.
pub async fn latest(db: &PgPool, household_id: Uuid) -> ApiResult<Vec<CardStatement>> {
    Ok(sqlx::query_as(concat!(
        "select distinct on (account_id) ",
        columns!(),
        " from card_statements where household_id = $1 order by account_id, cut_on desc"
    ))
    .bind(household_id)
    .fetch_all(db)
    .await?)
}
