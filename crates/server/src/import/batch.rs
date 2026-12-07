//! The record an import leaves: what it read, added, skipped and filled in.

use coinroost_normalizer::Normalization;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{ChainReport, Target, Upload, bank, date_range};
use crate::auth::Session;
use crate::error::{ApiError, ApiResult};

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ImportBatch {
    pub(crate) id: Uuid,
    account_id: Uuid,
    file_name: String,
    /// SHA-256 of the file, hexadecimal.
    #[sqlx(try_from = "Vec<u8>")]
    file_sha256: Hex,
    profile: String,
    /// Data rows in the file, the header excluded.
    rows_read: i32,
    added: i32,
    duplicates: i32,
    errors: i32,
    /// The first and last date among the rows read, duplicates included; empty when no row could be read.
    first_date: Option<Date>,
    last_date: Option<Date>,
    /// Known movements whose empty bank fields (balance, reference, code) this import filled in; empty on imports
    /// made before these fields were kept.
    filled: Option<i32>,
    /// Known movements where the file prints a different bank field than the one stored: the stored value stays.
    conflicts: Option<i32>,
    /// Neighbouring rows of the file whose running balances follow from one another.
    chain_links: Option<i32>,
    /// Places where they do not, the file's start against the account's last balance included: a movement may be
    /// missing there. The file is imported all the same.
    chain_breaks: Option<i32>,
    /// Lines that booked a movement a purchase alert had left pending, instead of adding one; empty on imports made
    /// before alerts were read.
    confirmed: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

#[derive(Serialize, ToSchema)]
#[serde(transparent)]
#[schema(value_type = String)]
pub struct Hex(String);

impl From<Vec<u8>> for Hex {
    fn from(bytes: Vec<u8>) -> Hex {
        use std::fmt::Write;
        Hex(bytes.iter().fold(String::with_capacity(64), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        }))
    }
}

/// SHA-256 of a file, hexadecimal.
pub fn file_hash(file: &[u8]) -> String {
    Hex::from(Sha256::digest(file).to_vec()).0
}

/// The household's imports, newest first.
pub async fn batches(db: &PgPool, household_id: Uuid) -> ApiResult<Vec<ImportBatch>> {
    Ok(sqlx::query_as(concat!(
        "select ",
        batch_columns!(),
        " from import_batches where household_id = $1 order by created_at desc, id"
    ))
    .bind(household_id)
    .fetch_all(db)
    .await?)
}

/// What an import did, for its record.
pub(super) struct Outcome<'a> {
    pub normalization: &'a Normalization,
    pub added: usize,
    pub fill: &'a bank::Fill,
    pub chain: Option<&'a ChainReport>,
}

/// The import's row in `import_batches`.
pub(super) async fn record(
    tx: &mut PgConnection,
    session: Session,
    target: &Target,
    upload: &Upload<'_>,
    outcome: &Outcome<'_>,
) -> ApiResult<ImportBatch> {
    let normalization = outcome.normalization;
    let range = date_range(normalization)?;
    let count = |n: usize| {
        i32::try_from(n)
            .map_err(|_| ApiError::invalid("file_too_long", "the file has too many rows".to_owned()))
    };
    let chain = |n: fn(&ChainReport) -> usize| outcome.chain.map(n).map(count).transpose();
    Ok(sqlx::query_as(concat!(
        "insert into import_batches (household_id, account_id, file_name, file_sha256, profile, rows_read, added,
                                     duplicates, errors, first_date, last_date, filled, conflicts, chain_links,
                                     chain_breaks, created_by)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16) returning ",
        batch_columns!()
    ))
    .bind(session.household_id)
    .bind(target.account_id)
    .bind(upload.name)
    .bind(Sha256::digest(upload.bytes).to_vec())
    .bind(&target.profile_id)
    .bind(count(normalization.summary.rows)?)
    .bind(count(outcome.added)?)
    .bind(count(normalization.transactions.len() - outcome.added)?)
    .bind(count(normalization.errors.len())?)
    .bind(range.map(|r| r.0))
    .bind(range.map(|r| r.1))
    .bind(count(outcome.fill.filled)?)
    .bind(count(outcome.fill.conflicts)?)
    .bind(chain(ChainReport::links)?)
    .bind(chain(ChainReport::break_count)?)
    .bind(session.user_id)
    .fetch_one(&mut *tx)
    .await?)
}

impl ImportBatch {
    /// Lines added, lines that confirmed a pending movement, and lines the account already had.
    pub fn counts(&self) -> (i32, i32, i32) {
        (self.added, self.confirmed.unwrap_or(0), self.duplicates)
    }
}

/// Records how many of the batch's new lines confirmed a pending movement: they are not counted as added.
pub(super) async fn confirmed(
    tx: &mut PgConnection,
    batch: ImportBatch,
    confirmed: usize,
) -> ApiResult<ImportBatch> {
    let confirmed = i32::try_from(confirmed).map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(sqlx::query_as(concat!(
        "update import_batches set added = added - $2, confirmed = $2 where id = $1 returning ",
        batch_columns!()
    ))
    .bind(batch.id)
    .bind(confirmed)
    .fetch_one(&mut *tx)
    .await?)
}
