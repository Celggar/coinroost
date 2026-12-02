//! What the bank prints besides date, amount and text: kept on each movement, filled in on movements already
//! stored without ever overwriting them, and checked as a running-balance chain inside the file and against the
//! account.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{Api, User};
use serde_json::{Value, json};
use sqlx::PgPool;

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

async fn upload(api: &Api, user: &User, account: &str, file: Vec<u8>) -> Value {
    let request = Request::builder()
        .method("POST")
        .uri(format!(
            "/api/v1/accounts/{account}/imports?file_name=statement.csv"
        ))
        .header(header::AUTHORIZATION, format!("Bearer {}", user.token))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(file))
        .unwrap();
    let (status, report) = api.send(request).await;
    assert_eq!(status, StatusCode::CREATED, "{report}");
    report
}

/// The fixture with only the movement rows dated on the given days (dd/mm); the odd-dated row always goes.
fn bac_days(days: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for line in BAC_FILE.split_inclusive(|&b| b == b'\n') {
        let movement = line.len() > 10 && line[0].is_ascii_digit() && (line[2] == b'/' || line[4] == b'/');
        if !movement
            || days
                .iter()
                .any(|d| line.starts_with(format!("{d}/2026").as_bytes()))
        {
            out.extend_from_slice(line);
        }
    }
    out
}

/// (balance, reference, code) of the leg the bank calls `reference`.
async fn bank_fields(db: &PgPool, reference: &str) -> (Option<i64>, Option<String>, Option<String>) {
    sqlx::query_as(
        "select bank_balance_minor, bank_reference, bank_type_code from legs
         where external_id = (select external_id from legs where bank_reference = $1)",
    )
    .bind(reference)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test]
async fn an_import_keeps_what_the_bank_prints(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Bank fields").await;
    let account = bac_account(&api, &user).await;
    let report = upload(&api, &user, &account, BAC_FILE.to_vec()).await;

    assert_eq!(
        bank_fields(&db, "100001").await,
        (Some(38674), Some("100001".to_owned()), Some("PT".to_owned()))
    );
    let (kept,): (i64,) = sqlx::query_as(
        "select count(*) from legs where bank_balance_minor is not null and bank_reference is not null
                                     and bank_type_code is not null and original_amount_minor is null",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(kept, 9);
    // The API gives them on each leg, so every client (the web, the assistant tools) can show them.
    let uri = format!("/api/v1/transactions?account_id={account}&limit=1000");
    let (_, list) = api.call("GET", &uri, Some(&user.token), None).await;
    let leg = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| &t["legs"][0])
        .find(|l| l["bank_reference"] == "100001")
        .unwrap();
    assert_eq!(
        [
            &leg["bank_balance_minor"],
            &leg["bank_type_code"],
            &leg["original_amount_minor"]
        ],
        [&json!(38674), &json!("PT"), &Value::Null]
    );
    // The row with an unreadable date is left out, so its neighbours' balances do not follow: a break there.
    assert_eq!(
        report["chain"],
        json!({ "links": 7, "breaks": [{ "older": "2026-05-18", "newer": "2026-05-22" }],
                "account_join": "not_checkable" })
    );
    let batch = &report["batch"];
    let counts = [
        &batch["filled"],
        &batch["conflicts"],
        &batch["chain_links"],
        &batch["chain_breaks"],
    ];
    assert_eq!(counts, [&json!(0), &json!(0), &json!(7), &json!(1)]);
}

#[sqlx::test]
async fn a_known_movement_is_filled_in_and_never_overwritten(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Fill in").await;
    let account = bac_account(&api, &user).await;
    upload(&api, &user, &account, BAC_FILE.to_vec()).await;
    // As if stored before the bank's fields were kept, except one movement whose code was set to something else.
    let ids: Vec<(String, String)> = sqlx::query_as("select external_id, bank_reference from legs")
        .fetch_all(&db)
        .await
        .unwrap();
    sqlx::query("update legs set bank_balance_minor = null, bank_reference = null, bank_type_code = null")
        .execute(&db)
        .await
        .unwrap();
    let other = &ids.iter().find(|(_, reference)| reference == "100002").unwrap().0;
    sqlx::query("update legs set bank_type_code = 'XX' where external_id = $1")
        .bind(other)
        .execute(&db)
        .await
        .unwrap();

    let batch = upload(&api, &user, &account, BAC_FILE.to_vec()).await["batch"].clone();
    let counts = [
        &batch["added"],
        &batch["duplicates"],
        &batch["filled"],
        &batch["conflicts"],
    ];
    assert_eq!(counts, [&json!(0), &json!(9), &json!(9), &json!(1)]);
    assert_eq!(
        bank_fields(&db, "100002").await,
        (Some(184_890), Some("100002".to_owned()), Some("XX".to_owned()))
    );
    assert_eq!(
        bank_fields(&db, "100001").await,
        (Some(38674), Some("100001".to_owned()), Some("PT".to_owned()))
    );

    // Everything is there now: the same file again fills nothing.
    let batch = upload(&api, &user, &account, BAC_FILE.to_vec()).await["batch"].clone();
    assert_eq!([&batch["filled"], &batch["conflicts"]], [&json!(0), &json!(1)]);
}

#[sqlx::test]
async fn a_file_meets_the_account_where_it_left_off(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Joint").await;
    let account = bac_account(&api, &user).await;
    let join = |report: &Value| report["chain"]["account_join"].as_str().unwrap().to_owned();

    // The account's last day, 9 May, has two equal purchases: its closing balance is the one neither starts from.
    let first = upload(&api, &user, &account, bac_days(&["02/05", "06/05", "09/05"])).await;
    assert_eq!(join(&first), "not_checkable");
    let next = upload(&api, &user, &account, bac_days(&["14/05", "15/05", "18/05"])).await;
    assert_eq!(join(&next), "continues");
    assert_eq!(next["batch"]["chain_breaks"], 0);
    // The movement of 20 May is missing between 18 and 22 May.
    let gap = upload(&api, &user, &account, bac_days(&["22/05", "31/05"])).await;
    assert_eq!(join(&gap), "break");
    assert_eq!(
        [&gap["batch"]["chain_links"], &gap["batch"]["chain_breaks"]],
        [&json!(1), &json!(1)]
    );
    // A file that shares movements with the account is checked by its own links.
    let again = upload(&api, &user, &account, BAC_FILE.to_vec()).await;
    assert_eq!(join(&again), "overlaps");
}
