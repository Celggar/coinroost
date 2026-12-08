//! What each account still waits on from its bank: the pending movements its purchase alerts made, their total, and
//! how many of them a statement should have booked by now and did not.

use serde::Serialize;
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiResult;
use crate::import::confirm::{WINDOW_DAYS, not_on_statement};

/// An account's pending movements; absent when it has none.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct PendingSummary {
    #[serde(skip)]
    account_id: Uuid,
    /// How many movements wait for the statement line that books them.
    count: i64,
    /// Their sum, in minor units of the account's currency: negative is money leaving the account.
    total_minor: i64,
    /// How many of them a statement already cut should have booked and did not (see a leg's `not_on_statement`).
    flagged: i64,
}

/// Each account of the household that has pending movements, with its summary.
pub(super) async fn of_household(db: &PgPool, household_id: Uuid) -> ApiResult<Vec<PendingSummary>> {
    Ok(sqlx::query_as(concat!(
        "select legs.account_id, count(*) as count, sum(legs.amount_minor)::bigint as total_minor,
                count(*) filter (where ",
        not_on_statement!("$2"),
        ") as flagged
         from legs where legs.household_id = $1 and legs.status = 'pending' group by legs.account_id"
    ))
    .bind(household_id)
    .bind(WINDOW_DAYS)
    .fetch_all(db)
    .await?)
}

impl PendingSummary {
    pub(super) fn account_id(&self) -> Uuid {
        self.account_id
    }
}
