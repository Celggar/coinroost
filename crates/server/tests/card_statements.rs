//! What a card statement says besides its movements: kept by the import that reads it, once per account and cut
//! date, never overwritten, given per account and as the latest on the account list, and added from kept files by a
//! re-read.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use coinroost_server::import_files;
use common::{Api, User};
use serde_json::{Value, json};
use sqlx::PgPool;

const CARD_FILE: &[u8] = include_bytes!("../../../spec/fixtures/bac-card/input.csv");

async fn account(api: &Api, user: &User, name: &str, kind: &str, profile: &str) -> String {
    let body = json!({ "name": name, "kind": kind, "currency": "USD", "namespace": name.to_lowercase(),
                       "profile": profile });
    let (status, account) = api
        .call("POST", "/api/v1/accounts", Some(&user.token), Some(body))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{account}");
    account["id"].as_str().unwrap().to_owned()
}

async fn upload(api: &Api, user: &User, account: &str) {
    let request = Request::builder()
        .method("POST")
        .uri(format!(
            "/api/v1/accounts/{account}/imports?file_name=statement.csv"
        ))
        .header(header::AUTHORIZATION, format!("Bearer {}", user.token))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(CARD_FILE.to_vec()))
        .unwrap();
    let (status, report) = api.send(request).await;
    assert_eq!(status, StatusCode::CREATED, "{report}");
}

async fn statements(api: &Api, user: &User, account: &str) -> (StatusCode, Value) {
    let uri = format!("/api/v1/accounts/{account}/statements");
    api.call("GET", &uri, Some(&user.token), None).await
}

/// The fixture's statement, owed amounts positive and its credit in the holder's favour negative, as printed.
fn printed() -> Value {
    json!({ "cut_on": "2026-05-03", "number": "202605", "minimum_minor": 2500, "minimum_due_on": "2026-05-19",
            "cash_minor": 11564, "cash_due_on": "2026-05-19", "previous_balance_minor": -5000,
            "closing_balance_minor": 112_850, "currency": "USD" })
}

#[sqlx::test]
async fn an_import_keeps_its_card_statement(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Card").await;
    let card = account(&api, &user, "Visa", "credit_card", "bac-card").await;
    let checking = account(&api, &user, "Checking", "checking", "bac-account").await;
    upload(&api, &user, &card).await;

    let (status, list) = statements(&api, &user, &card).await;
    assert_eq!((status, &list["items"]), (StatusCode::OK, &json!([printed()])));
    // The account list gives each account its latest statement, and none to the others.
    let (_, accounts) = api.call("GET", "/api/v1/accounts", Some(&user.token), None).await;
    let statement_of = |id: &str| {
        accounts["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap()["statement"]
            .clone()
    };
    assert_eq!(
        (statement_of(&card), statement_of(&checking)),
        (printed(), Value::Null)
    );

    // Another household's caller learns nothing about the account.
    let other = api.household("Other card").await;
    assert_eq!(statements(&api, &other, &card).await.0, StatusCode::NOT_FOUND);
}

async fn minimum(db: &PgPool) -> Vec<i64> {
    let rows: Vec<(i64,)> = sqlx::query_as("select minimum_minor from card_statements")
        .fetch_all(db)
        .await
        .unwrap();
    rows.into_iter().map(|(m,)| m).collect()
}

#[sqlx::test]
async fn a_statement_is_kept_once_and_never_overwritten(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Once").await;
    let card = account(&api, &user, "Visa", "credit_card", "bac-card").await;
    upload(&api, &user, &card).await;
    // A value set since, by hand or by an earlier reading, stays when the file comes again.
    sqlx::query("update card_statements set minimum_minor = 1")
        .execute(&db)
        .await
        .unwrap();
    upload(&api, &user, &card).await;
    assert_eq!(minimum(&db).await, [1]);
    let differs = import_files::rederive(&db, true).await.unwrap();
    assert!(
        differs.to_string().contains("statements added 0, differing 1"),
        "{differs}"
    );
    assert_eq!(minimum(&db).await, [1]);

    // A statement imported before statements were kept is added from the kept file, and only when applied.
    sqlx::query("delete from card_statements")
        .execute(&db)
        .await
        .unwrap();
    let dry = import_files::rederive(&db, false).await.unwrap();
    assert!(
        dry.to_string().contains("statements added 1, differing 0"),
        "{dry}"
    );
    assert_eq!(minimum(&db).await, Vec::<i64>::new());
    import_files::rederive(&db, true).await.unwrap();
    assert_eq!(
        statements(&api, &user, &card).await.1["items"],
        json!([printed()])
    );
}
