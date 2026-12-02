//! Reading a bank file for one of the household's accounts, and storing what it adds. The preview and the import
//! both go through here, so what a preview shows is what the import does.
//!
//! The server reads the file with the account's profile and namespace, so every `external_id` is computed here,
//! never taken from the caller. A transaction whose `external_id` the account already has is a duplicate and is
//! skipped, which makes importing the same file twice add nothing. New transactions are sorted by the household's
//! rules as they are at that moment.
//!
//! What the bank prints besides date, amount and text (running balance, reference, code) is kept with each
//! movement. A known movement gets the fields it lacks filled in, never overwritten; see [`bank`]. The file itself is
//! kept with its import, so it can be read again; see [`files`].

use std::collections::{HashMap, HashSet};

use axum::body::Bytes;
use coinroost_normalizer::detect::{AccountRule, Detection, detect};
use coinroost_normalizer::{Amount, Normalization, Profile, RowProblem, normalize};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use time::Date;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::Session;
use crate::error::{ApiError, ApiResult};
use crate::pairing;
use crate::sorting::{PayeeChoice, Sorter, payee_named};
use crate::validate;

/// The columns of an `import_batches` row, in the order `ImportBatch` reads them.
macro_rules! batch_columns {
    () => {
        "id, account_id, file_name, file_sha256, profile, rows_read, added, duplicates, errors, first_date,
         last_date, filled, conflicts, chain_links, chain_breaks, created_at"
    };
}

mod bank;
mod batch;
pub mod files;

pub use bank::ChainReport;
pub use batch::{ImportBatch, batches, file_hash};

/// The account a file is read for, and how.
pub struct Target {
    pub account_id: Uuid,
    pub profile_id: String,
    pub namespace: String,
    pub currency: String,
}

/// One of the household's accounts that can take imports.
pub async fn target(db: &PgPool, household_id: Uuid, account_id: Uuid) -> ApiResult<Target> {
    let account: Option<(Option<String>, String, String)> = sqlx::query_as(
        "select profile, namespace, currency from accounts where id = $1 and household_id = $2",
    )
    .bind(account_id)
    .bind(household_id)
    .fetch_optional(db)
    .await?;
    let (profile_id, namespace, currency) = account.ok_or(ApiError::NotFound)?;
    let profile_id = profile_id.ok_or_else(|| {
        ApiError::invalid("account_without_profile", "the account has no profile".to_owned())
    })?;
    if validate::minor_digits(&currency) != Some(2) {
        return Err(ApiError::invalid(
            "currency_not_supported",
            format!("imports into {currency} accounts are not supported yet"),
        ));
    }
    Ok(Target {
        account_id,
        profile_id,
        namespace,
        currency,
    })
}

/// Reads the file with the target's profile and namespace.
pub async fn read(file: Bytes, target: &Target) -> ApiResult<Normalization> {
    if file.is_empty() {
        return Err(ApiError::invalid("file_empty", "the file is empty".to_owned()));
    }
    let profile = Profile::find(&target.profile_id)
        .ok_or_else(|| ApiError::invalid("unknown_profile", format!("no profile {}", target.profile_id)))?;
    let namespace = target.namespace.clone();
    tokio::task::spawn_blocking(move || normalize(&file, &profile, &namespace))
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .map_err(|e| ApiError::invalid(unreadable_code(&e), e.to_string()))
}

/// The problem code for a file the profile cannot read.
fn unreadable_code(error: &coinroost_normalizer::Error) -> &'static str {
    match error {
        coinroost_normalizer::Error::Unreadable(_) => "file_unreadable",
        coinroost_normalizer::Error::MissingColumns { .. } => "file_missing_columns",
        coinroost_normalizer::Error::Unsupported(_) => "file_format_unsupported",
        coinroost_normalizer::Error::InvalidProfile(_) => "profile_invalid",
    }
}

/// Which of the household's accounts a file belongs to, read from the file itself.
pub enum Detected {
    Account(Uuid),
    /// The file fits several accounts; the person chooses.
    Ambiguous(Vec<Uuid>),
    NotFound,
}

pub async fn find_account(
    db: &PgPool,
    household_id: Uuid,
    file: Bytes,
    file_name: String,
) -> ApiResult<Detected> {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(Uuid, String, String, Vec<String>, Vec<String>, Option<String>, Option<String>)> =
        sqlx::query_as(
            "select id, namespace, profile, detect_markers, detect_card_prefixes, detect_label, detect_number_hash
             from accounts where household_id = $1 and profile is not null",
        )
        .bind(household_id)
        .fetch_all(db)
        .await?;
    let ids: HashMap<String, Uuid> = rows.iter().map(|r| (r.1.clone(), r.0)).collect();
    let rules: Vec<AccountRule> = rows
        .into_iter()
        .map(
            |(_, namespace, profile, markers, card_prefixes, label, number_hash)| AccountRule {
                namespace,
                profile,
                markers,
                card_prefixes,
                label,
                number_hash,
            },
        )
        .collect();
    let detection =
        tokio::task::spawn_blocking(move || detect(&file, &file_name, &Profile::builtin(), &rules))
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let id = |namespace: &String| ids.get(namespace).copied();
    Ok(match detection {
        Detection::Found(namespace) => id(&namespace).map_or(Detected::NotFound, Detected::Account),
        Detection::Ambiguous(namespaces) => Detected::Ambiguous(namespaces.iter().filter_map(id).collect()),
        Detection::NotFound => Detected::NotFound,
    })
}

/// The `external_id`s of the file that the account already has.
pub async fn known_ids(
    db: &mut PgConnection,
    account_id: Uuid,
    normalization: &Normalization,
) -> ApiResult<HashSet<String>> {
    let ids: Vec<&str> = normalization
        .transactions
        .iter()
        .map(|t| t.external_id.as_str())
        .collect();
    let known: Vec<(String,)> =
        sqlx::query_as("select external_id from legs where account_id = $1 and external_id = any($2)")
            .bind(account_id)
            .bind(&ids)
            .fetch_all(db)
            .await?;
    Ok(known.into_iter().map(|(id,)| id).collect())
}

#[derive(Serialize, ToSchema)]
pub struct RowFailure {
    /// Row number in the file, 1 being the header.
    row: usize,
    /// Why, stable across releases: `unreadable_date` or `unreadable_amount`. Clients show their own text for it.
    code: &'static str,
    /// The cell that could not be read, when there is one (the date as written).
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    /// Why, in English.
    reason: String,
}

/// The rows that could not be read, and why.
pub fn failures(normalization: &Normalization) -> Vec<RowFailure> {
    normalization
        .errors
        .iter()
        .map(|e| match &e.problem {
            RowProblem::UnreadableDate(text) => RowFailure {
                row: e.row,
                code: "unreadable_date",
                value: Some(text.clone()),
                reason: format!("unreadable date: {text}"),
            },
            RowProblem::UnreadableAmount => RowFailure {
                row: e.row,
                code: "unreadable_amount",
                value: None,
                reason: "no amount that can be read".to_owned(),
            },
        })
        .collect()
}

pub fn parse_date(text: &str) -> ApiResult<Date> {
    let format = time::macros::format_description!("[year]-[month]-[day]");
    Date::parse(text, format).map_err(|e| ApiError::Internal(format!("normalizer date {text}: {e}")))
}

/// The first and last date among the rows read, duplicates included.
pub fn date_range(normalization: &Normalization) -> ApiResult<Option<(Date, Date)>> {
    let mut range: Option<(Date, Date)> = None;
    for transaction in &normalization.transactions {
        let date = parse_date(&transaction.date)?;
        range = Some(range.map_or((date, date), |(first, last)| (first.min(date), last.max(date))));
    }
    Ok(range)
}

/// A statement file as it was uploaded.
pub struct Upload<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
}

/// Where an import's new transactions go: the caller's household, the account and the batch that records them.
#[derive(Clone, Copy)]
struct Destination<'a> {
    session: Session,
    target: &'a Target,
    batch_id: Uuid,
}

/// Adds the transactions the account does not have yet, fills in the bank fields of those it has, checks the
/// running balances, and records the import.
pub async fn store(
    db: &PgPool,
    session: Session,
    target: &Target,
    upload: &Upload<'_>,
    normalization: &Normalization,
) -> ApiResult<(ImportBatch, Option<ChainReport>)> {
    let mut tx = db.begin().await?;
    // One import at a time per account, so two uploads of one file cannot both add it.
    sqlx::query("select id from accounts where id = $1 for update")
        .bind(target.account_id)
        .execute(&mut *tx)
        .await?;
    let known = known_ids(&mut tx, target.account_id, normalization).await?;
    // Checked against the account as it was before this file.
    let chain = bank::check_chain(&mut tx, target.account_id, normalization, &known).await?;
    let fill = bank::fill_known(&mut tx, target.account_id, normalization).await?;
    let new: Vec<_> = normalization
        .transactions
        .iter()
        .filter(|t| !known.contains(&t.external_id))
        .collect();
    // New transactions are sorted by the rules as they are now; nothing already there is touched.
    let sorter = Sorter::load(&mut *tx, session.household_id).await?;
    let outcome = Outcome {
        normalization,
        added: new.len(),
        fill: &fill,
        chain: chain.as_ref(),
    };
    let batch = record(&mut tx, session, target, upload, &outcome).await?;
    files::keep(&mut tx, session.household_id, batch.id, upload.bytes).await?;
    let to = Destination {
        session,
        target,
        batch_id: batch.id,
    };
    for transaction in new {
        insert_new(&mut tx, to, &sorter, transaction).await?;
    }
    // Legs of transfers this file completes are paired now; the counterpart usually came with an earlier file.
    pairing::pair_imported(&mut tx, session.household_id, batch.id).await?;
    tx.commit().await?;
    Ok((batch, chain))
}

/// What an import did, for its record.
struct Outcome<'a> {
    normalization: &'a Normalization,
    added: usize,
    fill: &'a bank::Fill,
    chain: Option<&'a ChainReport>,
}

/// The import's row in `import_batches`.
async fn record(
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

/// One new transaction of the file, sorted by the rules, with its leg on the account.
async fn insert_new(
    tx: &mut PgConnection,
    to: Destination<'_>,
    sorter: &Sorter,
    transaction: &coinroost_normalizer::Transaction,
) -> ApiResult<()> {
    let household_id = to.session.household_id;
    let date = parse_date(&transaction.date)?;
    let amount = transaction.amount.minor_units();
    let decision = sorter.decide(&transaction.description, amount, to.target.account_id)?;
    let (rule_id, category_id, payee) = match decision {
        Some(d) => (Some(d.rule_id), d.category_id, d.payee),
        None => (None, None, None),
    };
    let payee_id = match payee {
        Some(PayeeChoice::Id(id)) => Some(id),
        Some(PayeeChoice::Name(name)) => Some(payee_named(&mut *tx, household_id, &name).await?),
        None => None,
    };
    let (id,): (Uuid,) = sqlx::query_as(
        "insert into transactions (household_id, date, description, category_id, category_set_by, payee_id,
                                   payee_set_by, rule_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8) returning id",
    )
    .bind(household_id)
    .bind(date)
    .bind(&transaction.description)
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
                           bank_type_code)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(household_id)
    .bind(to.target.account_id)
    .bind(amount)
    .bind(&to.target.currency)
    .bind(date)
    .bind(&transaction.description)
    .bind(&transaction.external_id)
    .bind(to.batch_id)
    .bind(transaction.bank.balance.map(Amount::minor_units))
    .bind(&transaction.bank.reference)
    .bind(&transaction.bank.type_code)
    .execute(&mut *tx)
    .await?;
    Ok(())
}
