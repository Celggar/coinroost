//! A statement line that books a pending movement confirms it instead of adding a second one.
//!
//! A purchase alert becomes a pending movement on the card's account (see [`crate::mail`]). When the statement that
//! books it is imported, the line with the same amount within [`WINDOW_DAYS`] of the alert's date takes that
//! movement over: the leg becomes booked with the line's date, text, id and bank fields, and the transaction keeps
//! its category, payee and the moment the alert gave. The nearest date wins, then the earliest alert.
//!
//! The window is measured: on 134 alerts against their statements, 116 lines were dated the alert's day, 13 a day
//! later, 2 two days later and 1 four days later (2026-12-07).

use coinroost_normalizer::{Normalization, Transaction};
use sqlx::PgConnection;
use uuid::Uuid;

use super::{Destination, parse_date};
use crate::error::ApiResult;

/// How many days apart an alert and the line that books it may be dated.
pub const WINDOW_DAYS: i32 = 5;

/// Books the account's pending movement this line confirms, if there is one.
pub(super) async fn book_pending(
    tx: &mut PgConnection,
    to: Destination<'_>,
    line: &Transaction,
) -> ApiResult<bool> {
    let date = parse_date(&line.date)?;
    let booked: Option<(Uuid,)> = sqlx::query_as(
        "with found as (
             select id from legs
             where account_id = $1 and status = 'pending' and amount_minor = $2
               and posted_on between $3::date - $4 and $3::date + $4
             order by abs(posted_on - $3::date), authorized_at, id
             limit 1 for update)
         update legs set status = 'booked', posted_on = $3, statement_text = $5, external_id = $6,
                         import_batch_id = $7, bank_balance_minor = $8, bank_reference = $9, bank_type_code = $10
         from found where legs.id = found.id
         returning legs.id",
    )
    .bind(to.target.account_id)
    .bind(line.amount.minor_units())
    .bind(date)
    .bind(WINDOW_DAYS)
    .bind(&line.description)
    .bind(&line.external_id)
    .bind(to.batch_id)
    .bind(line.bank.balance.map(coinroost_normalizer::Amount::minor_units))
    .bind(&line.bank.reference)
    .bind(&line.bank.type_code)
    .fetch_optional(&mut *tx)
    .await?;
    Ok(booked.is_some())
}

/// Whether the file's statement is already in, from an earlier import of the account.
pub(super) async fn statement_seen(
    tx: &mut PgConnection,
    account_id: Uuid,
    normalization: &Normalization,
) -> ApiResult<bool> {
    let Some(statement) = &normalization.statement else {
        return Ok(false);
    };
    let cut = parse_date(&statement.cut_date)?;
    let seen: Option<(i32,)> =
        sqlx::query_as("select 1 from card_statements where account_id = $1 and cut_on = $2")
            .bind(account_id)
            .bind(cut)
            .fetch_optional(&mut *tx)
            .await?;
    Ok(seen.is_some())
}

/// Adds the card and account numbers a statement printed to the account's, so the bank's mail about them finds it.
pub(super) async fn learn_last4(tx: &mut PgConnection, account_id: Uuid, last4: &[String]) -> ApiResult<()> {
    if last4.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "update accounts set last4 = array(select distinct n from unnest(last4 || $2::text[]) n order by n)
         where id = $1",
    )
    .bind(account_id)
    .bind(last4)
    .execute(&mut *tx)
    .await?;
    Ok(())
}
