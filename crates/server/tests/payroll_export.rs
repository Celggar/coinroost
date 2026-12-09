//! One employer's payroll as an Excel file: read back, it says what `GET /api/v1/payroll` says, in the page's
//! language; another household's employer has no file.

mod common;

use std::io::Cursor;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use calamine::{Data, Range, Reader, Xlsx, open_workbook_from_rs};
use coinroost_server::employers::{self, EmployersFile};
use common::sorting::{id, post};
use common::{Api, User};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

const EMPLOYERS: &str = r#"{ "employers": [
  { "name": "Acme Payroll", "match": "ACME", "account": "checking", "min_amount_minor": 70000,
    "amount_minor": 80000, "start": "2026-01" },
  { "name": "Nobody", "match": "NOBODY", "account": "checking", "min_amount_minor": 100, "amount_minor": 100,
    "start": "2026-01" } ] }"#;

/// Acme pays January's two fortnights, the second a day late, and nothing after: by 10 April it owes February's
/// and March's four. Nobody never pays.
async fn acme(api: &Api, user: &User) -> Vec<Value> {
    let body = json!({ "name": "Checking", "kind": "checking", "currency": "USD", "namespace": "checking" });
    let checking = id(&post(api, user, "/api/v1/accounts", body).await).to_owned();
    for (date, description) in [
        ("2026-01-15", "ACME PAGO"),
        ("2026-02-02", "ACME II QNA DE ENERO"),
        ("2026-04-09", "CAFE"),
    ] {
        let cents = if description == "CAFE" { -500 } else { 80000 };
        let legs = json!([{ "account_id": checking, "amount_minor": cents }]);
        post(
            api,
            user,
            "/api/v1/transactions",
            json!({ "date": date, "description": description, "legs": legs }),
        )
        .await;
    }
    let (_, me) = api.call("GET", "/api/v1/me", Some(&user.token), None).await;
    let household = me["household_id"].as_str().unwrap().parse().unwrap();
    employers::load(&api.db, household, &EmployersFile::from_json(EMPLOYERS).unwrap())
        .await
        .unwrap();
    let (status, body) = api
        .call("GET", "/api/v1/payroll?as_of=2026-04-10", Some(&user.token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["employers"].as_array().unwrap().clone()
}

/// The export's status, its file name and its bytes.
async fn export(api: &Api, token: &str, employer: &str, query: &str) -> (StatusCode, String, Vec<u8>) {
    let uri = format!("/api/v1/payroll/{employer}/export?{query}");
    let request = Request::get(uri).header(header::AUTHORIZATION, format!("Bearer {token}"));
    let response = api
        .app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let disposition = response
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .map(|v| v.to_str().unwrap().to_owned());
    let bytes = response.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, disposition.unwrap_or_default(), bytes)
}

fn sheets(bytes: Vec<u8>) -> Vec<(String, Range<Data>)> {
    let mut book: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes)).unwrap();
    book.worksheets()
}

/// One part of the file as text, e.g. `xl/styles.xml`.
fn part(bytes: &[u8], name: &str) -> String {
    let mut book = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    std::io::read_to_string(book.by_name(name).unwrap()).unwrap()
}

fn text(range: &Range<Data>, cell: (u32, u32)) -> String {
    range.get_value(cell).map(ToString::to_string).unwrap_or_default()
}

/// A number, or a date as its Excel serial.
fn number(range: &Range<Data>, cell: (u32, u32)) -> f64 {
    match range.get_value(cell) {
        Some(Data::Float(f)) => *f,
        Some(Data::DateTime(d)) => d.as_f64(),
        other => panic!("no number at {cell:?}: {other:?}"),
    }
}

fn serial(day: &Value) -> f64 {
    let day = time::Date::parse(
        day.as_str().unwrap(),
        &time::format_description::well_known::Iso8601::DATE,
    )
    .unwrap();
    f64::from(i32::try_from((day - time::macros::date!(1899 - 12 - 30)).whole_days()).unwrap())
}

#[sqlx::test]
async fn the_file_says_what_the_payroll_answer_says(db: PgPool) {
    let api = Api::new(db);
    let user = api.household("Export").await;
    let answer = acme(&api, &user).await;
    let acme = answer.iter().find(|e| e["name"] == "Acme Payroll").unwrap();
    let owed = acme["owed"].as_array().unwrap();
    assert_eq!(owed.len(), 4, "the case owes February's and March's fortnights");
    let (status, name, bytes) = export(
        &api,
        &user.token,
        acme["employer_id"].as_str().unwrap(),
        "as_of=2026-04-10&lang=en",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(name, "attachment; filename=\"acme-payroll-2026-04-10.xlsx\"");
    // A month named by the format follows the reader's language unless the format names its own.
    let styles = part(&bytes, "xl/styles.xml");
    let named: Vec<&str> = styles
        .split("formatCode=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|code| code.contains("mmm"))
        .collect();
    assert!(
        !named.is_empty() && named.iter().all(|code| code.starts_with("[$-409]")),
        "{named:?}"
    );
    let book = sheets(bytes);
    let (title, first) = &book[0];
    assert_eq!(title, "Owes you");
    assert_eq!(text(first, (0, 0)), "Acme Payroll: payments owed to you");
    assert_eq!(text(first, (1, 0)), "As of April 10, 2026");
    let total = acme["owed_total_minor"].as_f64().unwrap() / 100.0;
    assert_eq!(number(first, (3, 1)), total);
    assert_eq!(text(first, (4, 0)), "4\u{a0}fortnights owed");
    for (row, fortnight) in (7u32..).zip(owed) {
        assert_eq!(
            number(first, (row, 1)),
            serial(&fortnight["first_day"]),
            "row {row}"
        );
        assert_eq!(
            number(first, (row, 2)),
            serial(&fortnight["last_day"]),
            "row {row}"
        );
        assert_eq!(number(first, (row, 3)), serial(&fortnight["due_on"]), "row {row}");
        assert_eq!(
            number(first, (row, 4)),
            acme["amount_minor"].as_f64().unwrap() / 100.0,
            "row {row}"
        );
    }
    assert_eq!(text(first, (7, 0)), "First half of February 2026");
    assert_eq!(number(first, (11, 4)), total, "the total under the rows");
    let (title, history) = &book[1];
    assert_eq!(title, "History");
    let lines = acme["history"].as_array().unwrap();
    assert_eq!(history.end().unwrap().0, 3 + u32::try_from(lines.len()).unwrap());
    let states: Vec<String> = (4..4 + u32::try_from(lines.len()).unwrap())
        .map(|row| text(history, (row, 1)))
        .collect();
    assert_eq!(states, ["On time", "Late", "Owed", "Owed", "Owed", "Owed"]);
    assert_eq!(text(history, (5, 3)), "1\u{a0}day late");
    assert_eq!(number(history, (5, 5)), 800.0);
    assert_eq!(text(history, (5, 6)), "ACME II QNA DE ENERO");
}

#[sqlx::test]
async fn the_words_follow_the_page_and_a_quiet_employer_says_so(db: PgPool) {
    let api = Api::new(db);
    let user = api.household("Words").await;
    let answer = acme(&api, &user).await;
    let acme = answer.iter().find(|e| e["name"] == "Acme Payroll").unwrap();
    let (_, _, bytes) = export(
        &api,
        &user.token,
        acme["employer_id"].as_str().unwrap(),
        "as_of=2026-01-20&lang=es",
    )
    .await;
    // The Spanish words as the web's catalog has them: the sheet's and the page's are one source.
    let es: Value = serde_json::from_str(include_str!("../../../web/locales/es.json")).unwrap();
    let word = |key: &str| es[key].as_str().unwrap().to_owned();
    let book = sheets(bytes);
    assert_eq!(book[0].0, word("payroll.owes"));
    let as_of = text(&book[0].1, (1, 0));
    let january = word("payroll.export.months")
        .split(' ')
        .next()
        .unwrap()
        .to_owned();
    assert!(
        as_of.contains(&january) && as_of.contains("20") && as_of != "As of January 20, 2026",
        "{as_of}"
    );
    assert_eq!(number(&book[0].1, (3, 1)), 0.0);
    assert_eq!(text(&book[0].1, (4, 0)), word("payroll.owes_nothing"));
    let nobody = answer.iter().find(|e| e["name"] == "Nobody").unwrap();
    let (status, _, bytes) = export(
        &api,
        &user.token,
        nobody["employer_id"].as_str().unwrap(),
        "as_of=2026-04-10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let words = text(&sheets(bytes)[0].1, (3, 0));
    let said = word("payroll.no_deposits");
    assert!(words.starts_with(said.split('{').next().unwrap()), "{words}");
}

#[sqlx::test]
async fn another_household_gets_no_file(db: PgPool) {
    let api = Api::new(db);
    let owner = api.household("Owner").await;
    let answer = acme(&api, &owner).await;
    let employer = answer[0]["employer_id"].as_str().unwrap();
    let other = api.household("Other").await;
    acme(&api, &other).await;
    let (status, name, _) = export(&api, &other.token, employer, "as_of=2026-04-10").await;
    assert_eq!((status, name.as_str()), (StatusCode::NOT_FOUND, ""));
    let (status, _, _) = export(&api, &other.token, &uuid::Uuid::new_v4().to_string(), "").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = export(&api, "no-session", employer, "").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
