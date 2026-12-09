//! Bank mail becomes money: a purchase alert is a pending movement with the moment the bank authorized it, and the
//! statement line that books it confirms the same movement (keeping what was given to it meanwhile) instead of adding
//! a second one. Every message and file here is synthetic; the bank check's verdict is given, since it needs DNS.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use coinroost_server::mail::bank::{Kind, Verdict, Via};
use coinroost_server::mail::process::{Outcome, read_with};
use common::{Api, User};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Twelve lines from 3 Nov to 3 Dec 2026, card ending 2222, account ending 1111 (see its `make_input.py`).
const STATEMENT: &[u8] = include_bytes!("../../../spec/fixtures/bac-card-pdf/input.pdf");
/// A purchase alert's plain text, with `{last4}`, `{merchant}`, `{amount}`, `{when}` and `{state}` to fill in.
const ALERT: &str = include_str!("../../../spec/fixtures/bac-alert/alert.txt");
/// The same statement with its last line's amount unreadable.
const DAMAGED: &[u8] = include_bytes!("../../../spec/fixtures/bac-card-pdf-drop-line/input.pdf");

fn alert_verdict() -> Verdict {
    Verdict::Bank {
        kind: Kind::Alert,
        domain: "pa.bac.net".into(),
        via: Via::Dkim,
    }
}

/// A synthetic purchase alert for the card ending in `last4`; `when` on the bank's clock (UTC-6).
fn alert(last4: &str, merchant: &str, amount: &str, when: &str, state: &str) -> Vec<u8> {
    let text = ALERT
        .replace("{last4}", last4)
        .replace("{merchant}", merchant)
        .replace("{amount}", amount)
        .replace("{when}", when)
        .replace("{state}", state);
    format!(
        "From: notificacion_pa@pa.bac.net\r\nTo: bank@example.com\r\nSubject: alert\r\n\
         Message-ID: <{}@example.com>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n",
        Uuid::new_v4(),
        text.replace('\n', "\r\n")
    )
    .into_bytes()
}

/// A synthetic statement mail with the PDF attached.
fn statement_mail(pdf: &[u8]) -> Vec<u8> {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(pdf);
    let wrapped: Vec<&str> = encoded
        .as_bytes()
        .chunks(76)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    format!(
        "From: info@pa.baccredomatic.net\r\nTo: bank@example.com\r\nSubject: statement\r\n\
         Message-ID: <{}@example.com>\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nAttached.\r\n\
         --b\r\nContent-Type: application/pdf; name=\"EstadoCta_1_202612__1111.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"EstadoCta_1_202612__1111.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n{}\r\n--b--\r\n",
        Uuid::new_v4(),
        wrapped.join("\r\n")
    )
    .into_bytes()
}

async fn household(db: &PgPool, user: &User) -> Uuid {
    sqlx::query_scalar("select household_id from users where email = $1")
        .bind(&user.email)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn keep(db: &PgPool, household: Uuid, raw: &[u8]) -> Uuid {
    let (id,): (Uuid,) = sqlx::query_as(
        "insert into inbound_mail (household_id, message_id, raw) values ($1, $2, $3) returning id",
    )
    .bind(household)
    .bind(Uuid::new_v4().to_string())
    .bind(raw)
    .fetch_one(db)
    .await
    .unwrap();
    id
}

async fn read(db: &PgPool, household: Uuid, raw: &[u8], verdict: Verdict) -> Outcome {
    let id = keep(db, household, raw).await;
    read_with(db, id, verdict).await.unwrap()
}

async fn card(api: &Api, user: &User, last4: &[&str]) -> String {
    named_card(api, user, "Card", last4).await
}

async fn named_card(api: &Api, user: &User, name: &str, last4: &[&str]) -> String {
    let namespace = name.to_lowercase().replace(' ', "-");
    let body = json!({ "name": name, "kind": "credit_card", "currency": "USD", "namespace": namespace,
                       "profile": "bac-card-pdf" });
    let (status, account) = api
        .call("POST", "/api/v1/accounts", Some(&user.token), Some(body))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{account}");
    let id = account["id"].as_str().unwrap().to_owned();
    // As an earlier statement would have taught it.
    sqlx::query("update accounts set last4 = $2 where id = $1::uuid")
        .bind(&id)
        .bind(last4.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        .execute(&api.db)
        .await
        .unwrap();
    id
}

async fn upload(api: &Api, user: &User, account: &str, file: &[u8]) -> Value {
    let request = Request::builder()
        .method("POST")
        .uri(format!(
            "/api/v1/accounts/{account}/imports?file_name=statement.pdf"
        ))
        .header(header::AUTHORIZATION, format!("Bearer {}", user.token))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(file.to_vec()))
        .unwrap();
    let (status, report) = api.send(request).await;
    assert_eq!(status, StatusCode::CREATED, "{report}");
    report
}

async fn legs(api: &Api, user: &User) -> Vec<Value> {
    let (status, list) = api
        .call("GET", "/api/v1/transactions?limit=100", Some(&user.token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| {
            t["legs"].as_array().unwrap().iter().map(move |l| {
                let mut leg = l.clone();
                leg["description"] = t["description"].clone();
                leg["category_id"] = t["category_id"].clone();
                leg["date"] = t["date"].clone();
                leg
            })
        })
        .collect()
}

fn find<'a>(legs: &'a [Value], amount: i64, description: &str) -> Vec<&'a Value> {
    legs.iter()
        .filter(|l| l["amount_minor"] == amount && l["description"] == description)
        .collect()
}

#[sqlx::test]
async fn alerts_wait_pending_and_their_statement_lines_confirm_them(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Mail").await;
    let account = card(&api, &user, &["2222"]).await;
    let household = household(&db, &user).await;
    // Two equal coffees the statement prints on 3 Nov, a pharmacy it prints two days after its alert, one purchase
    // it never prints (dated well before the cut), one too close to the cut to be on it.
    for (merchant, amount, when) in [
        // An older coffee of the same amount, inside the window of the 3 Nov lines: the nearer ones must win.
        ("CAFE DE PRUEBA", "4.50", "2026/10/29-12:00:00"),
        ("CAFE DE PRUEBA", "4.5", "2026/11/03-07:15:00"),
        ("CAFE DE PRUEBA", "4.50", "2026/11/03-16:02:41"),
        ("FARMACIA FICTICIA", "19.99", "2026/11/16-22:30:05"),
        ("TIENDA QUE NO COBRO", "12.34", "2026/11/20-10:00:00"),
        // Another merchant for the amount of a line dated three days before it: a line never comes before its alert.
        ("OTRA TIENDA", "40", "2026/11/28-09:00:00"),
        ("COMPRA RECIENTE", "8", "2026/12/02-18:00:00"),
    ] {
        let outcome = read(
            &db,
            household,
            &alert("2222", merchant, amount, when, "Aprobada"),
            alert_verdict(),
        )
        .await;
        assert_eq!((outcome.code, outcome.detail.as_str()), ("alert", "pending"));
    }
    let before = legs(&api, &user).await;
    assert_eq!(before.len(), 7);
    assert!(before.iter().all(|l| l["status"] == "pending"));
    let pharmacy = find(&before, -1999, "FARMACIA FICTICIA")[0];
    // 22:30:05 on the bank's clock (UTC-6), the bank's own date kept.
    assert_eq!(pharmacy["authorized_at"], "2026-11-17T04:30:05Z");
    assert_eq!(pharmacy["posted_on"], "2026-11-16");

    // Meanwhile he sorts the pharmacy by hand.
    let (_, category) = api
        .call(
            "POST",
            "/api/v1/categories",
            Some(&user.token),
            Some(json!({ "name": "Health" })),
        )
        .await;
    let transaction = sqlx::query_scalar::<_, Uuid>("select transaction_id from legs where id = $1::uuid")
        .bind(pharmacy["id"].as_str().unwrap())
        .fetch_one(&db)
        .await
        .unwrap();
    let (status, _) = api
        .call(
            "PATCH",
            &format!("/api/v1/transactions/{transaction}"),
            Some(&user.token),
            Some(json!({ "category_id": category["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let report = upload(&api, &user, &account, STATEMENT).await;
    assert_eq!(
        (
            report["batch"]["confirmed"].as_i64(),
            report["batch"]["added"].as_i64()
        ),
        (Some(3), Some(9))
    );
    let after = legs(&api, &user).await;
    assert_eq!(after.len(), 16, "12 lines and the four alerts no line booked");
    let coffees = find(&after, -450, "CAFE DE PRUEBA");
    let booked: Vec<_> = coffees.iter().filter(|l| l["status"] == "booked").collect();
    assert_eq!(booked.len(), 2);
    assert!(
        booked
            .iter()
            .all(|l| l["posted_on"] == "2026-11-03" && !l["authorized_at"].is_null())
    );
    let older: Vec<_> = coffees.iter().filter(|l| l["status"] == "pending").collect();
    assert_eq!(older.len(), 1);
    assert_eq!(
        (
            older[0]["posted_on"].as_str(),
            older[0]["not_on_statement"].as_bool()
        ),
        (Some("2026-10-29"), Some(true))
    );
    let pharmacy = find(&after, -1999, "FARMACIA FICTICIA")[0];
    assert_eq!(pharmacy["status"], "booked");
    assert_eq!(pharmacy["posted_on"], "2026-11-18", "the statement's date");
    assert_eq!(pharmacy["category_id"], category["id"], "what he gave it stays");
    assert_eq!(pharmacy["authorized_at"], "2026-11-17T04:30:05Z");
    let missing = find(&after, -1234, "TIENDA QUE NO COBRO")[0];
    assert_eq!(
        (missing["status"].as_str(), missing["not_on_statement"].as_bool()),
        (Some("pending"), Some(true))
    );
    let other = find(&after, -4000, "OTRA TIENDA")[0];
    assert_eq!(
        (other["status"].as_str(), other["not_on_statement"].as_bool()),
        (Some("pending"), Some(true))
    );
    let fuel = find(&after, -4000, "GASOLINERA INVENTADA")[0];
    assert!(
        fuel["authorized_at"].is_null(),
        "the earlier line is not the alert's"
    );
    let recent = find(&after, -800, "COMPRA RECIENTE")[0];
    assert_eq!(
        (recent["status"].as_str(), recent["not_on_statement"].as_bool()),
        (Some("pending"), Some(false))
    );

    // The same statement again adds nothing; another copy of it (a damaged one here) neither.
    for file in [STATEMENT, DAMAGED] {
        let again = upload(&api, &user, &account, file).await;
        assert_eq!(
            (
                again["batch"]["added"].as_i64(),
                again["batch"]["confirmed"].as_i64()
            ),
            (Some(0), Some(0))
        );
    }
    assert_eq!(legs(&api, &user).await.len(), 16);
}

#[sqlx::test]
async fn a_late_alert_gives_its_moment_to_the_line_already_booked(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Late").await;
    let account = card(&api, &user, &[]).await;
    upload(&api, &user, &account, STATEMENT).await;
    let (last4,): (Vec<String>,) = sqlx::query_as("select last4 from accounts where id = $1::uuid")
        .bind(&account)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        last4,
        ["1111", "2222"],
        "the statement taught the account its numbers"
    );
    let raw = alert(
        "2222",
        "SUPER EJEMPLO",
        "84.15",
        "2026/11/02-20:00:00",
        "Aprobada",
    );
    let outcome = read(&db, household(&db, &user).await, &raw, alert_verdict()).await;
    assert_eq!(
        (outcome.code, outcome.detail.as_str()),
        ("alert", "matched a booked line")
    );
    let all = legs(&api, &user).await;
    assert_eq!(all.len(), 12);
    let line = find(&all, -8415, "SUPERMERCADO EJEMPLO CIUDAD")[0];
    assert_eq!(
        (line["status"].as_str(), line["authorized_at"].as_str()),
        (Some("booked"), Some("2026-11-03T02:00:00Z"))
    );
}

#[sqlx::test]
async fn only_an_approved_alert_from_the_bank_for_a_known_card_becomes_money_once(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Guard").await;
    card(&api, &user, &["2222"]).await;
    let household = household(&db, &user).await;
    let approved = alert(
        "2222",
        "CAFE DE PRUEBA",
        "4.50",
        "2026/11/03-07:15:00",
        "Aprobada",
    );
    let cases = [
        (
            alert("2222", "X", "1", "2026/11/03-07:15:00", "Rechazada"),
            alert_verdict(),
            "declined",
        ),
        (
            alert("9999", "X", "1", "2026/11/03-07:15:00", "Aprobada"),
            alert_verdict(),
            "no_account",
        ),
        (approved.clone(), Verdict::Refused("forged".into()), "refused"),
        (
            approved.clone(),
            Verdict::NotBank(Some("someone@example.com".into())),
            "not_bank",
        ),
        (
            b"From: notificacion_pa@pa.bac.net\r\n\r\nnothing here".to_vec(),
            alert_verdict(),
            "unreadable",
        ),
    ];
    for (raw, verdict, code) in cases {
        assert_eq!(read(&db, household, &raw, verdict).await.code, code);
    }
    assert_eq!(legs(&api, &user).await, Vec::<Value>::new());
    // Read twice, it is one movement.
    let id = keep(&db, household, &approved).await;
    assert_eq!(
        read_with(&db, id, alert_verdict()).await.unwrap().detail,
        "pending"
    );
    assert_eq!(
        read_with(&db, id, alert_verdict()).await.unwrap().detail,
        "already read (pending)"
    );
    assert_eq!(legs(&api, &user).await.len(), 1);
    let (outcome,): (String,) = sqlx::query_as("select outcome from inbound_mail where id = $1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(outcome, "alert");
}

#[sqlx::test]
async fn a_mailed_statement_is_imported_into_the_account_that_knows_its_numbers(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Statement").await;
    let statement = Verdict::Bank {
        kind: Kind::Statement {
            profile: "bac-card-pdf",
        },
        domain: "pa.baccredomatic.net".into(),
        via: Via::Arc,
    };
    let household = household(&db, &user).await;
    let outcome = read(&db, household, &statement_mail(STATEMENT), statement.clone()).await;
    assert_eq!(outcome.code, "no_account", "{}", outcome.detail);
    card(&api, &user, &["1111"]).await;
    let outcome = read(&db, household, &statement_mail(STATEMENT), statement.clone()).await;
    assert_eq!(outcome.code, "statement", "{}", outcome.detail);
    assert!(
        outcome.detail.ends_with("12 added, 0 confirmed, 0 known"),
        "{}",
        outcome.detail
    );
    assert_eq!(legs(&api, &user).await.len(), 12);
    // A statement whose movements do not add up is not imported.
    let damaged = read(&db, household, &statement_mail(DAMAGED), statement).await;
    assert_eq!(damaged.code, "unreadable", "{}", damaged.detail);
}

#[sqlx::test]
async fn the_assistant_is_told_a_movement_is_still_pending(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Assistant").await;
    card(&api, &user, &["2222"]).await;
    let raw = alert(
        "2222",
        "CAFE DE PRUEBA",
        "4.50",
        "2026/11/03-07:15:00",
        "Aprobada",
    );
    read(&db, household(&db, &user).await, &raw, alert_verdict()).await;
    let listed = common::assistant::Mcp::new(&db)
        .ok(&user.token, "list_transactions", json!({}))
        .await;
    let leg = &listed["transactions"][0]["legs"][0];
    assert_eq!(
        (leg["status"].as_str(), leg["authorized_at"].as_str()),
        (Some("pending"), Some("2026-11-03T13:15:00Z"))
    );
}

#[sqlx::test]
async fn a_card_whose_history_came_from_its_csv_takes_its_statement_pdf(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Switch").await;
    let body = json!({ "name": "Visa", "kind": "credit_card", "currency": "USD", "namespace": "visa",
                       "profile": "bac-card" });
    let (_, account) = api
        .call("POST", "/api/v1/accounts", Some(&user.token), Some(body))
        .await;
    let id = account["id"].as_str().unwrap();
    let send = async |profile: &str| {
        let request = Request::builder()
            .method("POST")
            .uri(format!(
                "/api/v1/accounts/{id}/imports?file_name=statement.pdf&profile={profile}"
            ))
            .header(header::AUTHORIZATION, format!("Bearer {}", user.token))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(STATEMENT.to_vec()))
            .unwrap();
        api.send(request).await
    };
    // A profile for another kind of account, or none at all, is refused.
    let (status, problem) = send("coopeduc").await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("profile_kind_mismatch"))
    );
    assert_eq!(send("no-such-profile").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, report) = send("bac-card-pdf").await;
    assert_eq!(
        (status, report["batch"]["added"].as_i64()),
        (StatusCode::CREATED, Some(12))
    );
    assert_eq!(report["batch"]["profile"], "bac-card-pdf");
}

#[sqlx::test]
async fn an_account_counts_what_waits_for_its_statement(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Pending").await;
    let account = card(&api, &user, &["2222"]).await;
    let quiet = {
        let body = json!({ "name": "Quiet", "kind": "credit_card", "currency": "USD", "namespace": "quiet" });
        let (status, made) = api
            .call("POST", "/api/v1/accounts", Some(&user.token), Some(body))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().unwrap().to_owned()
    };
    let household = household(&db, &user).await;
    // None of these is on the statement (cut 3 Dec): it should hold the first two, five or more days before its cut;
    // the third is a day too close to the cut and the fourth comes after it.
    for (merchant, amount, when) in [
        ("TIENDA QUE NO COBRO", "12.34", "2026/11/20-10:00:00"),
        ("BORDE DE LA VENTANA", "6.66", "2026/11/28-10:00:00"),
        ("CASI EN EL CORTE", "7.77", "2026/11/29-10:00:00"),
        ("COMPRA POSTERIOR", "30.01", "2026/12/05-10:00:00"),
    ] {
        read(
            &db,
            household,
            &alert("2222", merchant, amount, when, "Aprobada"),
            alert_verdict(),
        )
        .await;
    }
    upload(&api, &user, &account, STATEMENT).await;

    let (status, list) = api.call("GET", "/api/v1/accounts", Some(&user.token), None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let pending = |id: &str| {
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap()["pending"]
            .clone()
    };
    // The statement's twelve booked lines count for nothing; the other account has none of these.
    assert_eq!(
        pending(&account),
        json!({ "count": 4, "total_minor": -5678, "flagged": 2 })
    );
    assert_eq!(pending(&quiet), Value::Null);
    // The legs say the same as the account.
    let flagged = legs(&api, &user)
        .await
        .iter()
        .filter(|l| l["not_on_statement"] == true)
        .count();
    assert_eq!(flagged, 2);
}

/// Coverage answers «what do I still have to download from the bank?»: a purchase alert is not a statement, so a card
/// fed only by alerts has no data, and one whose last statement is old stays as old as that statement.
#[sqlx::test]
async fn coverage_counts_what_statements_booked_not_alerts(db: PgPool) {
    let api = Api::new(db.clone());
    let user = api.household("Coverage").await;
    let household = household(&db, &user).await;
    let fed = card(&api, &user, &["2222"]).await;
    upload(&api, &user, &fed, STATEMENT).await;
    let alerted = named_card(&api, &user, "Other card", &["3333"]).await;
    for last4 in ["2222", "3333"] {
        let outcome = read(
            &db,
            household,
            &alert(last4, "COMPRA RECIENTE", "8", "2026/12/18-18:00:00", "Aprobada"),
            alert_verdict(),
        )
        .await;
        assert_eq!((outcome.code, outcome.detail.as_str()), ("alert", "pending"));
    }
    let (status, coverage) = api
        .call(
            "GET",
            "/api/v1/coverage?today=2026-12-20",
            Some(&user.token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{coverage}");
    let item = |id: &str| {
        coverage["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["account_id"] == id)
            .cloned()
            .unwrap()
    };
    let fed = item(&fed);
    assert_eq!(
        (&fed["latest"], &fed["days_since"], &fed["delay"]),
        (&json!("2026-12-03"), &json!(17), &json!("warning"))
    );
    let alerted = item(&alerted);
    assert_eq!(
        (&alerted["latest"], &alerted["delay"]),
        (&Value::Null, &json!("no_data"))
    );
}
