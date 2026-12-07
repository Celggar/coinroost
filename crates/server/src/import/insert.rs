//! Writing one new movement: its transaction, sorted by the household's rules, and its leg on the account. A file's
//! line comes in booked; a purchase alert comes in pending, with the moment it was authorized.

use coinroost_normalizer::{Amount, Transaction};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{Destination, parse_date};
use crate::error::ApiResult;
use crate::sorting::{PayeeChoice, Sorter, payee_named};

/// One movement to write.
pub(crate) struct Movement<'a> {
    pub household_id: Uuid,
    pub account_id: Uuid,
    pub currency: &'a str,
    pub date: Date,
    /// Negative is money leaving the account.
    pub amount_minor: i64,
    pub description: &'a str,
    pub external_id: &'a str,
    pub import_batch_id: Option<Uuid>,
    pub bank: Option<&'a coinroost_normalizer::BankFields>,
    /// Set for a pending movement: when the bank authorized it, and the alert that said so.
    pub pending: Option<(OffsetDateTime, Uuid)>,
}

/// One new line of a file, booked.
pub(crate) async fn from_file(
    tx: &mut PgConnection,
    to: Destination<'_>,
    sorter: &Sorter,
    transaction: &Transaction,
) -> ApiResult<Uuid> {
    let movement = Movement {
        household_id: to.session.household_id,
        account_id: to.target.account_id,
        currency: &to.target.currency,
        date: parse_date(&transaction.date)?,
        amount_minor: transaction.amount.minor_units(),
        description: &transaction.description,
        external_id: &transaction.external_id,
        import_batch_id: Some(to.batch_id),
        bank: Some(&transaction.bank),
        pending: None,
    };
    write(tx, sorter, &movement).await
}

/// Writes the movement and returns its transaction's id.
pub(crate) async fn write(tx: &mut PgConnection, sorter: &Sorter, m: &Movement<'_>) -> ApiResult<Uuid> {
    let decision = sorter.decide(m.description, m.amount_minor, m.account_id)?;
    let (rule_id, category_id, payee) = match decision {
        Some(d) => (Some(d.rule_id), d.category_id, d.payee),
        None => (None, None, None),
    };
    let payee_id = match payee {
        Some(PayeeChoice::Id(id)) => Some(id),
        Some(PayeeChoice::Name(name)) => Some(payee_named(&mut *tx, m.household_id, &name).await?),
        None => None,
    };
    let (id,): (Uuid,) = sqlx::query_as(
        "insert into transactions (household_id, date, description, category_id, category_set_by, payee_id,
                                   payee_set_by, rule_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8) returning id",
    )
    .bind(m.household_id)
    .bind(m.date)
    .bind(m.description)
    .bind(category_id)
    .bind(category_id.map(|_| "rule"))
    .bind(payee_id)
    .bind(payee_id.map(|_| "rule"))
    .bind(rule_id)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "insert into legs (transaction_id, household_id, account_id, amount_minor, currency, posted_on,
                           statement_text, external_id, import_batch_id, bank_balance_minor, bank_reference,
                           bank_type_code, status, authorized_at, source_mail_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(id)
    .bind(m.household_id)
    .bind(m.account_id)
    .bind(m.amount_minor)
    .bind(m.currency)
    .bind(m.date)
    .bind(m.description)
    .bind(m.external_id)
    .bind(m.import_batch_id)
    .bind(m.bank.and_then(|b| b.balance).map(Amount::minor_units))
    .bind(m.bank.and_then(|b| b.reference.as_deref()))
    .bind(m.bank.and_then(|b| b.type_code.as_deref()))
    .bind(if m.pending.is_some() { "pending" } else { "booked" })
    .bind(m.pending.map(|p| p.0))
    .bind(m.pending.map(|p| p.1))
    .execute(&mut *tx)
    .await?;
    Ok(id)
}
