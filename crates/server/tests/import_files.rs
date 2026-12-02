//! The file of each import, kept byte for byte: stored by the import (never by the preview), attached by its hash to
//! imports made before files were kept, and read again to fill in what the bank printed without adding a movement.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use coinroost_server::import_files;
use common::{Api, User};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::macros::date;
use uuid::Uuid;

const BAC_FILE: &[u8] = include_bytes!("../../../spec/fixtures/bac-account/input.csv");

async fn bac_account(api: &Api, user: &User) -> String {
    let body = json!({ "name": "BAC", "kind": "checking", "currency": "USD", "namespace": "bac",
                       "profile": "bac-account" });
    let (status, account) = api
        .call("POST", "/api/v1/accounts", Some(&user.token), Some(body))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{account}");
    account["id"].as_str().unwrap().to_owned()
}

async fn post_file(api: &Api, user: &User, uri: &str, file: &[u8]) -> Value {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {}", user.token))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(file.to_vec()))
        .unwrap();
    let (status, body) = api.send(request).await;
    assert!(status.is_success(), "{status} {body}");
    body
}

async fn upload(api: &Api, user: &User, account: &str) -> Value {
    let uri = format!("/api/v1/accounts/{account}/imports?file_name=statement.csv");
    post_file(api, user, &uri, BAC_FILE).await
}

async fn household(db: &PgPool, user: &User) -> Uuid {
    let (id,): (Uuid,) = sqlx::query_as("select household_id from users where email = $1")
        .bind(&user.email)
        .fetch_one(db)
        .await
        .unwrap();
    id
}

async fn count(db: &PgPool, query: &'static str) -> i64 {
    let (n,): (i64,) = sqlx::query_as(query).fetch_one(db).await.unwrap();
    n
}

#[sqlx::test]
async fn an_import_keeps_its_file_and_a_preview_does_not(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Kept files").await;
    let account = bac_account(&api, &user).await;
    let preview = format!("/api/v1/imports/preview?file_name=statement.csv&account_id={account}");
    post_file(&api, &user, &preview, BAC_FILE).await;
    assert_eq!(count(&db, "select count(*) from import_files").await, 0);

    let first = upload(&api, &user, &account).await["batch"]["id"].clone();
    let (bytes, kept_by): (Vec<u8>, Uuid) =
        sqlx::query_as("select bytes, household_id from import_files where batch_id = $1::text::uuid")
            .bind(first.as_str())
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        (bytes.as_slice(), kept_by),
        (BAC_FILE, household(&db, &user).await)
    );

    // The same file again adds nothing and keeps its own copy; removing that import takes its copy with it.
    let again = upload(&api, &user, &account).await["batch"]["id"].clone();
    sqlx::query("delete from import_batches where id = $1::text::uuid")
        .bind(again.as_str())
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(count(&db, "select count(*) from import_files").await, 1);
}

#[sqlx::test]
async fn a_file_is_attached_only_to_imports_of_the_same_bytes(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Attach").await;
    let other = api.household("Neighbour").await;
    upload(&api, &user, &bac_account(&api, &user).await).await;
    upload(&api, &other, &bac_account(&api, &other).await).await;
    // As if both were imported before files were kept.
    sqlx::query("delete from import_files")
        .execute(&db)
        .await
        .unwrap();
    let mine = household(&db, &user).await;

    let edited = [BAC_FILE, b"\n"].concat();
    let none = import_files::attach(&db, mine, &edited).await.unwrap();
    assert_eq!((none.attached, none.without_file.len()), (0, 1));
    let attached = import_files::attach(&db, mine, BAC_FILE).await.unwrap();
    assert_eq!((attached.attached, attached.without_file.len()), (1, 0));
    // The neighbour's import of the same bytes is theirs to attach.
    let theirs = "select count(*) from import_files f join users u on u.household_id = f.household_id
                  where u.email = 'neighbour@example.com'";
    assert_eq!(count(&db, theirs).await, 0);
    let twice = import_files::attach(&db, mine, BAC_FILE).await.unwrap();
    assert_eq!(twice.attached, 0);
}

/// (legs, legs with a balance, the code of the movement the bank calls 100002).
async fn legs(db: &PgPool) -> (i64, i64, Option<String>) {
    sqlx::query_as(
        "select count(*), count(bank_balance_minor),
                max(bank_type_code) filter (where external_id = (select external_id from legs where amount_minor = 146216))
         from legs",
    )
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test]
async fn a_kept_file_is_read_again_without_adding_a_movement(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Reread").await;
    let account = bac_account(&api, &user).await;
    // Imported twice: the file is read once.
    upload(&api, &user, &account).await;
    upload(&api, &user, &account).await;
    // As if imported before the bank's fields were kept, one code since set by hand, one movement since removed.
    sqlx::query("update legs set bank_balance_minor = null, bank_reference = null, bank_type_code = null")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("update legs set bank_type_code = 'XX' where amount_minor = 146216")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "delete from transactions where id = (select transaction_id from legs where amount_minor = -2000)",
    )
    .execute(&db)
    .await
    .unwrap();
    let before = legs(&db).await;
    assert_eq!(before, (8, 0, Some("XX".to_owned())));

    let dry = import_files::rederive(&db, false).await.unwrap();
    assert_eq!(legs(&db).await, before);
    let applied = import_files::rederive(&db, true).await.unwrap();
    for report in [&dry, &applied] {
        let found = report.files[0].outcome.as_ref().unwrap();
        let counts = [found.rows, found.filled, found.conflicts, found.missing];
        assert_eq!((report.files.len(), counts), (1, [9, 8, 1, 1]));
        assert_eq!(found.breaks, [(date!(2026 - 05 - 18), date!(2026 - 05 - 22))]);
    }
    assert_eq!(legs(&db).await, (8, 8, Some("XX".to_owned())));

    let again = import_files::rederive(&db, true).await.unwrap();
    let found = again.files[0].outcome.as_ref().unwrap();
    assert_eq!([found.filled, found.conflicts, found.missing], [0, 1, 1]);
}
