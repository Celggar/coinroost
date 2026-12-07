//! Mail delivered to the household: a bank's statements and alerts, as a mail router hands them over (see
//! migration `0013_inbound_mail`).
//!
//! - Only a `mail` token delivers ([`MailToken`]), and a `mail` token opens nothing else ([`crate::auth`]).
//! - A message is kept byte for byte, once per Message-ID within the household; a message without one is known by
//!   the SHA-256 of its bytes. Delivering it again keeps nothing more, so a router may retry freely.
//! - Nothing is read out of it here: who sent it and what it says are checked when statements and alerts are read.

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use sqlx::PgPool;
use uuid::Uuid;

pub mod alert;
pub mod bank;
pub mod cli;
pub mod process;

use crate::AppState;
use crate::auth::{AnySession, bearer, token_hash};
use crate::error::{ApiError, ApiResult, Reason};
use crate::import::file_hash;
use crate::tokens;

/// The largest message kept, as the mail routers allow (Cloudflare Email Routing takes 25 MiB).
pub const MAX_MAIL_BYTES: usize = 25 * 1024 * 1024;

/// The caller of a delivery: a live `mail` token and the household it delivers to.
#[derive(Clone, Copy, Debug)]
pub struct MailToken {
    pub token_id: Uuid,
    pub household_id: Uuid,
}

impl<S> FromRequestParts<S> for MailToken
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<MailToken, ApiError> {
        let Some(token) = bearer(&parts.headers).filter(|t| t.starts_with(tokens::PREFIX)) else {
            // A live session is known but does not deliver mail (403); anything else is no caller at all (401).
            AnySession::from_request_parts(parts, state).await?;
            return Err(mail_token_required());
        };
        let state = AppState::from_ref(state);
        let row: Option<(Uuid, Uuid, String)> = sqlx::query_as(
            "with used as (update api_tokens set last_used_at = now() where token_hash = $1 and revoked_at is null
                           returning id, user_id, scope)
             select used.id, u.household_id, used.scope from used join users u on u.id = used.user_id",
        )
        .bind(token_hash(&token))
        .fetch_optional(&state.db)
        .await?;
        let (token_id, household_id, scope) = row.ok_or(ApiError::Unauthorized)?;
        if scope != "mail" {
            return Err(mail_token_required());
        }
        Ok(MailToken {
            token_id,
            household_id,
        })
    }
}

fn mail_token_required() -> ApiError {
    ApiError::Forbidden(Reason::new(
        "mail_token_required",
        "only a mail token delivers mail".to_owned(),
    ))
}

/// A `mail` token used anywhere but the delivery of mail: refused with 403, so a mail router that leaks its token
/// gives away no reading and no writing ([`crate::auth`] calls this for every API token).
pub fn refuse_mail_token(scope: &str) -> ApiResult<()> {
    if scope == "mail" {
        return Err(ApiError::Forbidden(Reason::new(
            "mail_only_token",
            "this token may only deliver mail".to_owned(),
        )));
    }
    Ok(())
}

/// The Message-ID header's value as written, if the message has one. Headers end at the first empty line; a
/// folded header goes on in lines that start with a space or a tab (RFC 5322 §2.2.3).
pub fn message_id(raw: &[u8]) -> Option<String> {
    let mut value: Option<String> = None;
    for line in raw.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            break;
        }
        if let Some(current) = value.as_mut() {
            if line[0] == b' ' || line[0] == b'\t' {
                current.push_str(String::from_utf8_lossy(line).trim());
                continue;
            }
            break;
        }
        let Some(colon) = line.iter().position(|b| *b == b':') else {
            continue;
        };
        if line[..colon].eq_ignore_ascii_case(b"message-id") {
            value = Some(String::from_utf8_lossy(&line[colon + 1..]).trim().to_owned());
        }
    }
    value.filter(|v| !v.is_empty() && v.len() <= 998)
}

/// What a delivery kept.
pub struct Kept {
    pub id: Uuid,
    pub message_id: String,
    /// False when the household already had this message: nothing more was kept.
    pub new: bool,
}

/// Keeps the message for the household, once per Message-ID.
pub async fn keep(db: &PgPool, caller: MailToken, raw: &[u8]) -> ApiResult<Kept> {
    if raw.is_empty() {
        return Err(ApiError::invalid("empty_message", "the message is empty"));
    }
    let message_id = message_id(raw).unwrap_or_else(|| format!("sha256:{}", file_hash(raw)));
    let inserted: Option<(Uuid,)> = sqlx::query_as(
        "insert into inbound_mail (household_id, message_id, raw, token_id) values ($1, $2, $3, $4)
         on conflict (household_id, message_id) do nothing returning id",
    )
    .bind(caller.household_id)
    .bind(&message_id)
    .bind(raw)
    .bind(caller.token_id)
    .fetch_optional(db)
    .await?;
    if let Some((id,)) = inserted {
        return Ok(Kept {
            id,
            message_id,
            new: true,
        });
    }
    let (id,): (Uuid,) =
        sqlx::query_as("select id from inbound_mail where household_id = $1 and message_id = $2")
            .bind(caller.household_id)
            .bind(&message_id)
            .fetch_one(db)
            .await?;
    Ok(Kept {
        id,
        message_id,
        new: false,
    })
}

#[cfg(test)]
mod tests {
    use super::message_id;

    #[test]
    fn reads_the_message_id_header() {
        let raw = b"From: a@example.com\r\nMessage-ID: <abc@example.com>\r\nSubject: x\r\n\r\nbody";
        assert_eq!(message_id(raw).as_deref(), Some("<abc@example.com>"));
    }

    #[test]
    fn any_case_and_folded() {
        let raw = b"message-id:\r\n <folded@example.com>\r\nSubject: x\r\n\r\nbody";
        assert_eq!(message_id(raw).as_deref(), Some("<folded@example.com>"));
    }

    #[test]
    fn stops_at_the_body() {
        let raw = b"From: a@example.com\r\n\r\nMessage-ID: <in-body@example.com>\r\n";
        assert_eq!(message_id(raw), None);
    }

    #[test]
    fn bare_newlines_too() {
        let raw = b"Subject: x\nMessage-Id: <lf@example.com>\n\nbody";
        assert_eq!(message_id(raw).as_deref(), Some("<lf@example.com>"));
    }
}
