//! The bank's own fields on each movement (running balance, reference, code): filling them in on movements the
//! account already has, and checking that the running balances leave no movement out.

use std::collections::HashSet;

use coinroost_normalizer::{Amount, Chain, Normalization};
use serde::Serialize;
use sqlx::PgConnection;
use time::Date;
use utoipa::ToSchema;
use uuid::Uuid;

use super::parse_date;
use crate::error::ApiResult;

/// Known movements filled in, and known movements whose stored value differs from the file's.
pub struct Fill {
    pub filled: usize,
    pub conflicts: usize,
}

/// Fills the empty bank fields of the movements the account already has from this file. A stored value is never
/// overwritten: when the file prints a different one, the movement counts as a conflict.
pub async fn fill_known(
    db: &mut PgConnection,
    account_id: Uuid,
    normalization: &Normalization,
) -> ApiResult<Fill> {
    let rows = &normalization.transactions;
    let ids: Vec<&str> = rows.iter().map(|t| t.external_id.as_str()).collect();
    let balances: Vec<Option<i64>> = rows
        .iter()
        .map(|t| t.bank.balance.map(Amount::minor_units))
        .collect();
    let references: Vec<Option<&str>> = rows.iter().map(|t| t.bank.reference.as_deref()).collect();
    let codes: Vec<Option<&str>> = rows.iter().map(|t| t.bank.type_code.as_deref()).collect();
    let (filled, conflicts): (i64, i64) = sqlx::query_as(
        "with file as (
             select * from unnest($2::text[], $3::bigint[], $4::text[], $5::text[])
                 as f(external_id, balance, reference, type_code)
         ), stored as (
             select l.id, l.bank_balance_minor as b, l.bank_reference as r, l.bank_type_code as t, f.*
             from legs l join file f on f.external_id = l.external_id
             where l.account_id = $1
         ), filled as (
             update legs l
             set bank_balance_minor = coalesce(s.b, s.balance),
                 bank_reference = coalesce(s.r, s.reference),
                 bank_type_code = coalesce(s.t, s.type_code)
             from stored s
             where l.id = s.id
               and ((s.b is null and s.balance is not null) or (s.r is null and s.reference is not null)
                    or (s.t is null and s.type_code is not null))
             returning l.id
         )
         select (select count(*) from filled),
                (select count(*) from stored where b <> balance or r <> reference or t <> type_code)",
    )
    .bind(account_id)
    .bind(&ids)
    .bind(&balances)
    .bind(&references)
    .bind(&codes)
    .fetch_one(db)
    .await?;
    let count = |n: i64| usize::try_from(n).unwrap_or(0);
    Ok(Fill {
        filled: count(filled),
        conflicts: count(conflicts),
    })
}

/// Two neighbouring rows whose balances do not follow from one another: a movement may be missing between them.
#[derive(Serialize, ToSchema)]
pub struct ChainBreak {
    older: Date,
    newer: Date,
}

/// How the file's first balance meets the balances the account already has.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountJoin {
    /// The file shares movements with the account, so its own links already cover the joint.
    Overlaps,
    /// The file starts after the account's last balance and goes on from it.
    Continues,
    /// The file starts after the account's last balance and does not go on from it: a movement may be missing.
    Break,
    /// There is no stored balance to meet, or the last stored day has no single closing balance.
    NotCheckable,
}

/// The running-balance check of one import.
#[derive(Serialize, ToSchema)]
pub struct ChainReport {
    links: usize,
    breaks: Vec<ChainBreak>,
    account_join: AccountJoin,
}

impl ChainReport {
    /// Breaks inside the file plus a break where it meets the account.
    pub fn break_count(&self) -> usize {
        self.breaks.len() + usize::from(self.account_join == AccountJoin::Break)
    }

    pub fn links(&self) -> usize {
        self.links
    }

    /// The days on either side of each break inside the file, older first.
    pub fn break_days(&self) -> Vec<(Date, Date)> {
        self.breaks.iter().map(|b| (b.older, b.newer)).collect()
    }
}

/// Checks the file's running balances, inside the file and against the account, before anything is stored. None
/// when the file prints no balance.
pub async fn check_chain(
    db: &mut PgConnection,
    account_id: Uuid,
    normalization: &Normalization,
    known: &HashSet<String>,
) -> ApiResult<Option<ChainReport>> {
    let rows = &normalization.transactions;
    let Some(chain) = Chain::of(rows) else {
        return Ok(None);
    };
    let mut breaks = Vec::with_capacity(chain.breaks.len());
    for &i in &chain.breaks {
        let (a, b) = (parse_date(&rows[i].date)?, parse_date(&rows[i + 1].date)?);
        breaks.push(ChainBreak {
            older: a.min(b),
            newer: a.max(b),
        });
    }
    let account_join = if rows.iter().any(|t| known.contains(&t.external_id)) {
        AccountJoin::Overlaps
    } else {
        join_account(db, account_id, normalization, &chain).await?
    };
    Ok(Some(ChainReport {
        links: chain.links,
        breaks,
        account_join,
    }))
}

/// The file's opening balance against the closing balance of the account's last day with balances. Movements of
/// one day have no order, so that day's closing balance is the one no other movement of the day starts from.
async fn join_account(
    db: &mut PgConnection,
    account_id: Uuid,
    normalization: &Normalization,
    chain: &Chain,
) -> ApiResult<AccountJoin> {
    let rows = &normalization.transactions;
    let Some(opening) = chain.opening(rows) else {
        return Ok(AccountJoin::NotCheckable);
    };
    let first = rows
        .iter()
        .map(|t| t.date.as_str())
        .min()
        .map(parse_date)
        .transpose()?;
    let last_day: Vec<(Date, i64, i64)> = sqlx::query_as(
        "select posted_on, amount_minor, bank_balance_minor from legs
         where account_id = $1 and bank_balance_minor is not null
           and posted_on = (select max(posted_on) from legs where account_id = $1 and bank_balance_minor is not null)",
    )
    .bind(account_id)
    .fetch_all(db)
    .await?;
    let Some(&(day, _, _)) = last_day.first() else {
        return Ok(AccountJoin::NotCheckable);
    };
    // A file that starts on or before that day without sharing a movement with it has no joint to check.
    if first.is_none_or(|first| first <= day) {
        return Ok(AccountJoin::NotCheckable);
    }
    let opens: Vec<i64> = last_day
        .iter()
        .map(|&(_, amount, balance)| balance - amount)
        .collect();
    let mut closing = last_day
        .iter()
        .map(|&(_, _, balance)| balance)
        .filter(|b| !opens.contains(b));
    Ok(match (closing.next(), closing.next()) {
        (Some(close), None) if close == opening.minor_units() => AccountJoin::Continues,
        (Some(_), None) => AccountJoin::Break,
        _ => AccountJoin::NotCheckable,
    })
}
