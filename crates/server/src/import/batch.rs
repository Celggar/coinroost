//! The record an import leaves: what it read, added, skipped and filled in.

use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiResult;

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
