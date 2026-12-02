//! Mail delivered to the household: only a mail token delivers, a mail token opens nothing else, a message is kept
//! byte for byte once per Message-ID, one without a Message-ID is known by its bytes, a household never gets another's
//! mail, and the caps hold when the API is called directly.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use coinroost_server::tokens::{self, Scope};
use common::{Api, User};
use serde_json::Value;

const STATEMENT: &[u8] = b"From: Bank <statements@bank.example>\r\nTo: home@example.com\r\n\
Subject: Your statement\r\nMessage-ID: <statement-1@bank.example>\r\n\r\nThe statement is attached.\r\n";

async fn deliver(api: &Api, token: Option<&str>, raw: &[u8]) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method("POST")
        .uri("/api/v1/mail")
        .header(header::CONTENT_TYPE, "message/rfc822");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    api.send(request.body(Body::from(raw.to_vec())).unwrap()).await
}

async fn mail_token(api: &Api, user: &User) -> String {
    tokens::add(&api.db, &user.email, "mail router", Scope::Mail)
        .await
        .unwrap()
}

/// The messages kept for the user's household, oldest first: (Message-ID, bytes).
async fn kept(api: &Api, user: &User) -> Vec<(String, Vec<u8>)> {
    sqlx::query_as(
        "select m.message_id, m.raw from inbound_mail m join users u on u.household_id = m.household_id
         where u.email = $1 order by m.received_at, m.id",
    )
    .bind(&user.email)
    .fetch_all(&api.db)
    .await
    .unwrap()
}

#[sqlx::test]
async fn a_mail_token_delivers_once_per_message_id(db: sqlx::PgPool) {
    let api = Api::new(db);
    let user = api.household("Mail Home").await;
    let token = mail_token(&api, &user).await;

    let (status, body) = deliver(&api, Some(&token), STATEMENT).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["message_id"], "<statement-1@bank.example>");

    // A router that retries gets the same message back and nothing more is kept.
    let (again, repeat) = deliver(&api, Some(&token), STATEMENT).await;
    assert_eq!(again, StatusCode::OK, "{repeat}");
    assert_eq!(repeat["id"], body["id"]);
    assert_eq!(
        kept(&api, &user).await,
        vec![("<statement-1@bank.example>".to_owned(), STATEMENT.to_vec())]
    );
}

#[sqlx::test]
async fn a_message_without_message_id_is_known_by_its_bytes(db: sqlx::PgPool) {
    let api = Api::new(db);
    let user = api.household("No Id Home").await;
    let token = mail_token(&api, &user).await;
    let first = b"From: Bank <alerts@bank.example>\r\nSubject: Purchase\r\n\r\nUSD 12.50 at a shop\r\n";
    let second = b"From: Bank <alerts@bank.example>\r\nSubject: Purchase\r\n\r\nUSD 13.50 at a shop\r\n";

    let (status, body) = deliver(&api, Some(&token), first).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(
        body["message_id"].as_str().unwrap().starts_with("sha256:"),
        "{body}"
    );
    assert_eq!(deliver(&api, Some(&token), first).await.0, StatusCode::OK);
    // Another message without a Message-ID is another message, not a repeat.
    assert_eq!(deliver(&api, Some(&token), second).await.0, StatusCode::CREATED);
    assert_eq!(kept(&api, &user).await.len(), 2);
}

#[sqlx::test]
async fn only_a_live_mail_token_delivers(db: sqlx::PgPool) {
    let api = Api::new(db);
    let user = api.household("Guarded Home").await;

    assert_eq!(deliver(&api, None, STATEMENT).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        deliver(&api, Some("crt_not-a-token"), STATEMENT).await.0,
        StatusCode::UNAUTHORIZED
    );
    // A logged-in session and a write token are the household's, but they do not deliver mail.
    let (status, body) = deliver(&api, Some(&user.token), STATEMENT).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "mail_token_required");
    let write = tokens::add(&api.db, &user.email, "assistant", Scope::Write)
        .await
        .unwrap();
    let (status, body) = deliver(&api, Some(&write), STATEMENT).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "mail_token_required");

    let token = mail_token(&api, &user).await;
    assert!(tokens::revoke(&api.db, &user.email, "mail router").await.unwrap());
    assert_eq!(
        deliver(&api, Some(&token), STATEMENT).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(kept(&api, &user).await.len(), 0);
}

#[sqlx::test]
async fn a_mail_token_opens_nothing_else(db: sqlx::PgPool) {
    let api = Api::new(db);
    let user = api.household("Sealed Home").await;
    let token = mail_token(&api, &user).await;

    for (method, uri) in [
        ("GET", "/api/v1/accounts"),
        ("GET", "/api/v1/transactions"),
        ("GET", "/api/v1/me"),
        ("POST", "/api/v1/transactions"),
    ] {
        let (status, body) = api.call(method, uri, Some(&token), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
        assert_eq!(body["code"], "mail_only_token", "{method} {uri}");
    }
}

#[sqlx::test]
async fn a_household_gets_only_its_own_mail(db: sqlx::PgPool) {
    let api = Api::new(db);
    let home = api.household("First Home").await;
    let other = api.household("Second Home").await;
    let (home_token, other_token) = (mail_token(&api, &home).await, mail_token(&api, &other).await);

    // The same message delivered to two households is kept by each, apart.
    assert_eq!(
        deliver(&api, Some(&home_token), STATEMENT).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        deliver(&api, Some(&other_token), STATEMENT).await.0,
        StatusCode::CREATED
    );
    assert_eq!(kept(&api, &home).await.len(), 1);
    assert_eq!(kept(&api, &other).await.len(), 1);
}

#[sqlx::test]
async fn the_caps_hold(db: sqlx::PgPool) {
    let api = Api::new(db);
    let user = api.household("Capped Home").await;
    let token = mail_token(&api, &user).await;

    let (status, body) = deliver(&api, Some(&token), b"").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "empty_message");

    let mut big = STATEMENT.to_vec();
    big.resize(25 * 1024 * 1024 + 1, b'x');
    assert_eq!(
        deliver(&api, Some(&token), &big).await.0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    // At the cap exactly, it is kept.
    big.truncate(25 * 1024 * 1024);
    assert_eq!(deliver(&api, Some(&token), &big).await.0, StatusCode::CREATED);
    assert_eq!(kept(&api, &user).await.len(), 1);
}
