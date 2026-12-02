//! The file of each import, kept as it was uploaded. A kept file can be read again with its account's profile to
//! fill in what the bank printed on movements already stored ([`rederive`]), and a file imported before files were
//! kept can be attached to its imports by its hash ([`attach`]).

use std::fmt;

use axum::body::Bytes;
use coinroost_normalizer::Normalization;
use sqlx::{PgConnection, PgPool};
use time::Date;
use uuid::Uuid;

use super::statements::{self, Kept, Owner};
use super::{Target, bank, known_ids, read, target};
use crate::error::ApiResult;

/// Keeps the uploaded file with its import, in the import's transaction.
pub(super) async fn keep(
    tx: &mut PgConnection,
    household_id: Uuid,
    batch_id: Uuid,
    bytes: &[u8],
) -> ApiResult<()> {
    sqlx::query("insert into import_files (batch_id, household_id, bytes) values ($1, $2, $3)")
        .bind(batch_id)
        .bind(household_id)
        .bind(bytes)
        .execute(tx)
        .await?;
    Ok(())
}

/// What attaching a file did.
pub struct Attached {
    /// Imports made from exactly these bytes that had no file and keep this one now.
    pub attached: u64,
    /// The household's imports that still have no file: file name, account, day imported.
    pub without_file: Vec<(String, String, Date)>,
}

/// Keeps a file for every import of the household made from exactly these bytes (the same SHA-256) that has none
/// yet: imports made before files were kept. Bytes no import was made from are attached to nothing.
pub async fn attach(db: &PgPool, household_id: Uuid, bytes: &[u8]) -> ApiResult<Attached> {
    let attached = sqlx::query(
        "insert into import_files (batch_id, household_id, bytes)
         select id, household_id, $2 from import_batches where household_id = $1 and file_sha256 = sha256($2)
         on conflict (batch_id) do nothing",
    )
    .bind(household_id)
    .bind(bytes)
    .execute(db)
    .await?
    .rows_affected();
    let without_file = sqlx::query_as(
        "select b.file_name, a.name, (b.created_at at time zone 'UTC')::date
         from import_batches b join accounts a on a.id = b.account_id
         where b.household_id = $1 and not exists (select 1 from import_files f where f.batch_id = b.id)
         order by b.created_at, b.id",
    )
    .bind(household_id)
    .fetch_all(db)
    .await?;
    Ok(Attached {
        attached,
        without_file,
    })
}

impl fmt::Display for Attached {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "attached to {} imports", self.attached)?;
        writeln!(f, "imports without their file: {}", self.without_file.len())?;
        for (file, account, day) in &self.without_file {
            writeln!(f, "  {day} {account}: {file}")?;
        }
        Ok(())
    }
}

/// One kept file read again.
pub struct Reread {
    pub account: String,
    pub file_name: String,
    /// What it found, or why the account's profile cannot read it now.
    pub outcome: Result<Found, String>,
}

/// What a kept file holds against its account.
pub struct Found {
    pub rows: usize,
    /// Movements whose empty bank fields it filled in.
    pub filled: usize,
    /// Movements where it prints another bank field than the one stored, which stays.
    pub conflicts: usize,
    /// Rows the account does not have: a re-read never adds a movement, so they are only counted.
    pub missing: usize,
    pub links: usize,
    /// Neighbouring rows whose running balances do not follow: a movement may be missing between those days.
    pub breaks: Vec<(Date, Date)>,
    /// What became of the file's statement summary, when it has one.
    pub statement: Option<Kept>,
}

/// The kept files read again, and whether what they filled in was kept.
pub struct Rederived {
    pub files: Vec<Reread>,
    pub applied: bool,
}

/// Reads every kept file again with its account's profile and namespace, oldest import first, and fills in the bank
/// fields its movements lack: no movement is added and no stored value changes. A file kept for several imports of
/// one account is read once. Without `apply`, everything is rolled back at the end and the report says what applying
/// would do.
pub async fn rederive(db: &PgPool, apply: bool) -> ApiResult<Rederived> {
    let kept: Vec<(Uuid, Uuid, Uuid, String, String)> = sqlx::query_as(
        "select batch_id, household_id, account_id, file_name, name from (
             select distinct on (b.account_id, b.file_sha256) f.batch_id, b.household_id, b.account_id,
                    b.file_name, a.name, b.created_at
             from import_files f join import_batches b on b.id = f.batch_id join accounts a on a.id = b.account_id
             order by b.account_id, b.file_sha256, b.created_at
         ) first_import order by name, account_id, created_at",
    )
    .fetch_all(db)
    .await?;
    let mut tx = db.begin().await?;
    let mut files = Vec::with_capacity(kept.len());
    for (batch_id, household_id, account_id, file_name, account) in kept {
        let (bytes,): (Vec<u8>,) = sqlx::query_as("select bytes from import_files where batch_id = $1")
            .bind(batch_id)
            .fetch_one(&mut *tx)
            .await?;
        let outcome = match readable(db, household_id, account_id, bytes).await {
            Ok((target, normalization)) => {
                let owner = Owner::new(household_id, &target, batch_id);
                Ok(reread(&mut tx, &owner, &normalization).await?)
            }
            Err(why) => Err(why),
        };
        files.push(Reread {
            account,
            file_name,
            outcome,
        });
    }
    if apply {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    Ok(Rederived {
        files,
        applied: apply,
    })
}

/// The file read with its account's profile as it is now, or why it cannot be.
async fn readable(
    db: &PgPool,
    household_id: Uuid,
    account_id: Uuid,
    bytes: Vec<u8>,
) -> Result<(Target, Normalization), String> {
    let target = target(db, household_id, account_id)
        .await
        .map_err(|e| e.to_string())?;
    let normalization = read(Bytes::from(bytes), &target)
        .await
        .map_err(|e| e.to_string())?;
    Ok((target, normalization))
}

/// Fills in what the file prints on the movements the account has, with the account locked as an import locks it.
async fn reread(tx: &mut PgConnection, owner: &Owner<'_>, normalization: &Normalization) -> ApiResult<Found> {
    let account_id = owner.account_id;
    sqlx::query("select id from accounts where id = $1 for update")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    let known = known_ids(tx, account_id, normalization).await?;
    let chain = bank::check_chain(tx, account_id, normalization, &known).await?;
    let fill = bank::fill_known(tx, account_id, normalization).await?;
    let statement = statements::keep(tx, owner, normalization.statement.as_ref()).await?;
    let rows = &normalization.transactions;
    Ok(Found {
        rows: rows.len(),
        filled: fill.filled,
        conflicts: fill.conflicts,
        missing: rows.iter().filter(|t| !known.contains(&t.external_id)).count(),
        links: chain.as_ref().map_or(0, bank::ChainReport::links),
        breaks: chain.map(|c| c.break_days()).unwrap_or_default(),
        statement,
    })
}

impl fmt::Display for Rederived {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut account = None;
        for file in &self.files {
            if account != Some(&file.account) {
                writeln!(f, "{}", file.account)?;
                account = Some(&file.account);
            }
            match &file.outcome {
                Ok(found) => write_found(f, &file.file_name, found)?,
                Err(why) => writeln!(f, "  {}: cannot be read: {why}", file.file_name)?,
            }
        }
        let found: Vec<&Found> = self
            .files
            .iter()
            .filter_map(|r| r.outcome.as_ref().ok())
            .collect();
        let sum = |n: fn(&Found) -> usize| found.iter().map(|x| n(x)).sum::<usize>();
        let statements = |kept: Kept| found.iter().filter(|x| x.statement == Some(kept)).count();
        writeln!(
            f,
            "files {}, unreadable {}, filled {}, conflicts {}, not in the account {}, breaks {}, statements added {}, \
             differing {}",
            self.files.len(),
            self.files.len() - found.len(),
            sum(|x| x.filled),
            sum(|x| x.conflicts),
            sum(|x| x.missing),
            sum(|x| x.breaks.len()),
            statements(Kept::Added),
            statements(Kept::Differs)
        )?;
        f.write_str(if self.applied {
            "applied"
        } else {
            "dry run: nothing was kept; --apply keeps it"
        })
    }
}

/// One file's line of the report, its balance breaks and what became of its statement.
fn write_found(f: &mut fmt::Formatter<'_>, file_name: &str, found: &Found) -> fmt::Result {
    writeln!(
        f,
        "  {file_name}: rows {}, filled {}, conflicts {}, not in the account {}, balance links {}, breaks {}",
        found.rows,
        found.filled,
        found.conflicts,
        found.missing,
        found.links,
        found.breaks.len()
    )?;
    for (older, newer) in &found.breaks {
        writeln!(f, "    break between {older} and {newer}")?;
    }
    match found.statement {
        Some(Kept::Added) => writeln!(f, "    statement added"),
        Some(Kept::Same) => writeln!(f, "    statement already kept"),
        Some(Kept::Differs) => writeln!(f, "    statement differs from the one kept, which stays"),
        None => Ok(()),
    }
}
