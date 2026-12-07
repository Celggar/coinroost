//! Delivering a bank's mail to the household (see [`crate::mail`]).

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiResult, Problem};
use crate::mail::{self, MAX_MAIL_BYTES, MailToken};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(deliver_mail))
        .layer(DefaultBodyLimit::max(MAX_MAIL_BYTES))
}

#[derive(Serialize, ToSchema)]
pub struct Delivered {
    id: Uuid,
    /// The message's Message-ID, or `sha256:<hex>` of its bytes when it has none.
    message_id: String,
}

/// Keeps one message, exactly as it arrived (RFC 5322), for the household of the `mail` token. Delivering the same
/// Message-ID again answers 200 and keeps nothing more, so a mail router may retry.
#[utoipa::path(post, path = "/api/v1/mail", tag = "mail",
    request_body(content = Vec<u8>, content_type = "message/rfc822", description = "The whole message, headers and body"),
    security(("bearer" = [])),
    responses(
        (status = CREATED, description = "Kept", body = Delivered),
        (status = OK, description = "Already kept: nothing more was kept", body = Delivered),
        (status = UNAUTHORIZED, description = "No live token", body = Problem),
        (status = FORBIDDEN, description = "A token that is not a mail token", body = Problem),
        (status = PAYLOAD_TOO_LARGE, description = "Over 25 MiB"),
        (status = UNPROCESSABLE_ENTITY, description = "An empty message", body = Problem)))]
async fn deliver_mail(State(state): State<AppState>, caller: MailToken, raw: Bytes) -> ApiResult<Response> {
    let kept = mail::keep(&state.db, caller, &raw).await?;
    if kept.new {
        // A line for whoever watches the server's log; never what the message says.
        eprintln!("mail {}: {} bytes", kept.id, raw.len());
        mail::cli::read_in_background(state.db.clone());
    }
    let status = if kept.new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    let body = Delivered {
        id: kept.id,
        message_id: kept.message_id,
    };
    Ok((status, Json(body)).into_response())
}
