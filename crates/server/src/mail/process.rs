//! Reading kept mail: what the bank sent becomes money, everything else is noted and left alone.
//!
//! Each message is read once and gets an outcome (`inbound_mail.outcome`), with a short note for people:
//!
//! - `not_bank`: not from an address Coinroost reads; `refused`: from a bank's address, but nothing proves the bank
//!   sent it ([`super::bank`]).
//! - `alert`: a purchase alert. It becomes a pending movement on the card's account, with the moment the bank
//!   authorized it; or, when a statement already booked that purchase, its movement takes the moment.
//!   `declined`: an alert for a purchase that did not go through.
//! - `statement`: a card statement whose PDF was imported like an uploaded file; its lines confirm pending movements.
//! - `no_account`: no account knows the card or account number yet. It is read again after every statement import,
//!   since a statement teaches its account the numbers it prints.
//! - `unreadable`: the bank's mail could not be read (an alert without its fields, a statement that does not add up).
//!
//! The raw message stays as it came, so it can be read again.

use std::time::Duration;

use coinroost_normalizer::{Profile, normalize};
use mail_auth::MessageAuthenticator;
use mail_parser::MessageParser;
use sqlx::PgPool;
use uuid::Uuid;

use super::alert::{self, Alert};
use super::bank::{self, Kind, Verdict};
use crate::auth::Session;
use crate::error::{ApiError, ApiResult};
use crate::import::confirm::WINDOW_DAYS;
use crate::import::insert::{self, Movement};
use crate::import::{self, Target, Upload};
use crate::sorting::Sorter;

/// One reading at a time, so a delivery and a catch-up never read the same message twice at once.
static READING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What reading a message gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The `inbound_mail.outcome` code.
    pub code: &'static str,
    pub detail: String,
}

impl Outcome {
    fn new(code: &'static str, detail: impl Into<String>) -> Outcome {
        Outcome {
            code,
            detail: detail.into(),
        }
    }
}

/// The DNS resolver the signature checks use. A public one: a home router's resolver can mangle the long TXT
/// answers DKIM keys need (measured: a 2048-bit key read as a temporary error through one, fine through these).
pub fn authenticator() -> ApiResult<MessageAuthenticator> {
    MessageAuthenticator::new_cloudflare().map_err(|e| ApiError::Internal(format!("DNS resolver: {e}")))
}

/// Reads every message not read yet, and those waiting for an account, oldest first. Returns how many it read.
pub async fn catch_up(db: &PgPool, authenticator: &MessageAuthenticator) -> ApiResult<usize> {
    let _one = READING.lock().await;
    let ids: Vec<(Uuid,)> = sqlx::query_as(
        "select id from inbound_mail where processed_at is null or outcome = 'no_account' order by received_at, id",
    )
    .fetch_all(db)
    .await?;
    for (id,) in &ids {
        read_one(db, authenticator, *id).await?;
    }
    Ok(ids.len())
}

/// Reads one message and records the outcome.
pub async fn read_one(db: &PgPool, authenticator: &MessageAuthenticator, id: Uuid) -> ApiResult<Outcome> {
    let (raw,): (Vec<u8>,) = sqlx::query_as("select raw from inbound_mail where id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let verdict = tokio::time::timeout(Duration::from_secs(30), bank::check(authenticator, &raw))
        .await
        .unwrap_or_else(|_| Verdict::Refused("the signature check timed out".to_owned()));
    read_with(db, id, verdict).await
}

/// Reads one message as the bank check judged it, and records the outcome. Tests give the verdict here, since the
/// check itself needs DNS.
pub async fn read_with(db: &PgPool, id: Uuid, verdict: Verdict) -> ApiResult<Outcome> {
    let row: Option<(Uuid, Vec<u8>, Option<Uuid>)> = sqlx::query_as(
        "select m.household_id, m.raw,
                coalesce(t.user_id, (select u.id from users u where u.household_id = m.household_id
                                     order by u.created_at, u.id limit 1))
         from inbound_mail m left join api_tokens t on t.id = m.token_id where m.id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let (household_id, raw, user_id) = row.ok_or(ApiError::NotFound)?;
    let user_id = user_id.ok_or_else(|| ApiError::Internal("a household without users".to_owned()))?;
    let session = Session {
        user_id,
        household_id,
    };
    let outcome = match verdict {
        Verdict::NotBank(from) => Outcome::new("not_bank", from.unwrap_or_default()),
        Verdict::Refused(why) => Outcome::new("refused", why),
        Verdict::Bank {
            kind: Kind::Alert, ..
        } => read_alert(db, session, id, &raw).await?,
        Verdict::Bank {
            kind: Kind::Statement { profile },
            ..
        } => read_statement(db, session, profile, &raw).await?,
    };
    sqlx::query(
        "update inbound_mail set processed_at = now(), outcome = $2, detail = left($3, 500) where id = $1",
    )
    .bind(id)
    .bind(outcome.code)
    .bind(&outcome.detail)
    .execute(db)
    .await?;
    Ok(outcome)
}

/// The account of the household that knows these last four digits, when exactly one does.
async fn account_for(db: &PgPool, household_id: Uuid, last4: &[String]) -> ApiResult<Option<(Uuid, String)>> {
    let found: Vec<(Uuid, String)> =
        sqlx::query_as("select id, currency from accounts where household_id = $1 and last4 && $2::text[]")
            .bind(household_id)
            .bind(last4)
            .fetch_all(db)
            .await?;
    Ok(if found.len() == 1 {
        found.into_iter().next()
    } else {
        None
    })
}

async fn read_alert(db: &PgPool, session: Session, mail_id: Uuid, raw: &[u8]) -> ApiResult<Outcome> {
    let text = MessageParser::default()
        .parse(raw)
        .and_then(|m| m.body_text(0).map(std::borrow::Cow::into_owned));
    let alert = match text.as_deref().map(alert::read) {
        Some(Ok(alert)) => alert,
        Some(Err(why)) => return Ok(Outcome::new("unreadable", why)),
        None => return Ok(Outcome::new("unreadable", "no text")),
    };
    if !alert.approved {
        return Ok(Outcome::new("declined", alert.kind.clone().unwrap_or_default()));
    }
    let Some((account_id, currency)) =
        account_for(db, session.household_id, std::slice::from_ref(&alert.last4)).await?
    else {
        return Ok(Outcome::new(
            "no_account",
            format!("no account knows the card ending {}", alert.last4),
        ));
    };
    if currency != alert.currency {
        return Ok(Outcome::new(
            "unreadable",
            format!("an alert in {}", alert.currency),
        ));
    }
    let detail = record_alert(db, session, mail_id, (account_id, &currency), &alert).await?;
    Ok(Outcome::new("alert", detail))
}

/// The alert's movement: the moment added to the booked line it matches, or a new pending one.
async fn record_alert(
    db: &PgPool,
    session: Session,
    mail_id: Uuid,
    (account_id, currency): (Uuid, &str),
    alert: &Alert,
) -> ApiResult<String> {
    let mut tx = db.begin().await?;
    sqlx::query("select id from accounts where id = $1 for update")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    let done: Option<(String,)> = sqlx::query_as("select status from legs where source_mail_id = $1")
        .bind(mail_id)
        .fetch_optional(&mut *tx)
        .await?;
    if let Some((status,)) = done {
        return Ok(format!("already read ({status})"));
    }
    let amount_minor = -alert.amount.minor_units();
    let date = alert.date();
    let booked: Option<(Uuid,)> = sqlx::query_as(
        "with found as (
             select id from legs
             where account_id = $1 and status = 'booked' and amount_minor = $2 and authorized_at is null
               and posted_on between $3::date - $4 and $3::date + $4
             order by abs(posted_on - $3::date), id limit 1 for update)
         update legs set authorized_at = $5, source_mail_id = $6 from found where legs.id = found.id
         returning legs.id",
    )
    .bind(account_id)
    .bind(amount_minor)
    .bind(date)
    .bind(WINDOW_DAYS)
    .bind(alert.authorized_at)
    .bind(mail_id)
    .fetch_optional(&mut *tx)
    .await?;
    let detail = if booked.is_some() {
        "matched a booked line".to_owned()
    } else {
        let sorter = Sorter::load(&mut *tx, session.household_id).await?;
        let external_id = format!("mail:{mail_id}");
        let movement = Movement {
            household_id: session.household_id,
            account_id,
            currency,
            date,
            amount_minor,
            description: &alert.merchant,
            external_id: &external_id,
            import_batch_id: None,
            bank: None,
            pending: Some((alert.authorized_at, mail_id)),
        };
        insert::write(&mut tx, &sorter, &movement).await?;
        "pending".to_owned()
    };
    tx.commit().await?;
    Ok(detail)
}

async fn read_statement(db: &PgPool, session: Session, profile_id: &str, raw: &[u8]) -> ApiResult<Outcome> {
    let Some(message) = MessageParser::default().parse(raw) else {
        return Ok(Outcome::new("unreadable", "the message cannot be read"));
    };
    let pdfs: Vec<(String, Vec<u8>)> = message
        .attachments()
        .filter(|p| p.is_content_type("application", "pdf") || p.attachment_name().is_some_and(is_pdf_name))
        .map(|p| {
            (
                p.attachment_name().unwrap_or("statement.pdf").to_owned(),
                p.decoded().into_owned(),
            )
        })
        .collect();
    if pdfs.is_empty() {
        return Ok(Outcome::new("unreadable", "no PDF attached"));
    }
    let profile =
        Profile::find(profile_id).ok_or_else(|| ApiError::Internal(format!("no profile {profile_id}")))?;
    let mut notes = Vec::new();
    for (name, bytes) in &pdfs {
        let note = import_pdf(db, session, &profile, name, bytes).await?;
        if note.code != "statement" {
            return Ok(note);
        }
        notes.push(note.detail);
    }
    Ok(Outcome::new("statement", notes.join("; ")))
}

fn is_pdf_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".pdf")
}

/// One attached statement, imported into the account that knows its numbers.
async fn import_pdf(
    db: &PgPool,
    session: Session,
    profile: &Profile,
    name: &str,
    bytes: &[u8],
) -> ApiResult<Outcome> {
    // Read once to learn the numbers it prints, then again with the account's namespace for its ids.
    let first = read_pdf(bytes, profile, "probe").await?;
    let Some(statement) = first.as_ref().and_then(|n| n.statement.as_ref()) else {
        return Ok(Outcome::new(
            "unreadable",
            format!("{name}: no statement summary"),
        ));
    };
    if statement.difference.is_none_or(|d| !d.is_zero()) {
        return Ok(Outcome::new(
            "unreadable",
            format!("{name}: the movements do not add up to the balance"),
        ));
    }
    let Some((account_id, _)) = account_for(db, session.household_id, &statement.last4).await? else {
        return Ok(Outcome::new(
            "no_account",
            format!("{name}: no account knows its numbers"),
        ));
    };
    let base = import::target_any_profile(db, session.household_id, account_id).await?;
    let target = Target {
        profile_id: profile.id.clone(),
        ..base
    };
    let Some(normalization) = read_pdf(bytes, profile, &target.namespace).await? else {
        return Ok(Outcome::new("unreadable", format!("{name}: cannot be read")));
    };
    let upload = Upload { name, bytes };
    let (batch, _) = import::store(db, session, &target, &upload, &normalization).await?;
    let report = batch.counts();
    Ok(Outcome::new(
        "statement",
        format!(
            "{name}: {} added, {} confirmed, {} known",
            report.0, report.1, report.2
        ),
    ))
}

async fn read_pdf(
    bytes: &[u8],
    profile: &Profile,
    namespace: &str,
) -> ApiResult<Option<coinroost_normalizer::Normalization>> {
    let (bytes, profile, namespace) = (bytes.to_vec(), profile.clone(), namespace.to_owned());
    let read = tokio::task::spawn_blocking(move || normalize(&bytes, &profile, &namespace).ok())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(read)
}
