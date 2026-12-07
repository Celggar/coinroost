use super::{Alert, read};
use time::macros::datetime;

/// A synthetic alert's plain text (see `spec/fixtures/bac-alert/alert.txt`).
const TEMPLATE: &str = include_str!("../../../../../spec/fixtures/bac-alert/alert.txt");

fn text(state: &str) -> String {
    TEMPLATE
        .replace("{last4}", "0042")
        .replace("{merchant}", "CAFE DE PRUEBA")
        .replace("{amount}", "1,234.5")
        .replace("{when}", "2026/11/03-23:41:17")
        .replace("{state}", state)
}

#[test]
fn reads_every_field() {
    let alert: Alert = read(&text("Aprobada")).unwrap();
    assert_eq!((alert.brand.as_str(), alert.last4.as_str()), ("VISA", "0042"));
    assert_eq!(alert.merchant, "CAFE DE PRUEBA");
    assert_eq!(
        (alert.amount.minor_units(), alert.currency.as_str()),
        (123_450, "USD")
    );
    assert_eq!(alert.kind.as_deref(), Some("Tarjeta Presente"));
    assert!(alert.approved);
    // 23:41 on the bank's clock is 05:41 UTC the next day; the bank's date stays the 3rd.
    assert_eq!(alert.authorized_at, datetime!(2026-11-04 05:41:17 UTC));
    assert_eq!(alert.date().to_string(), "2026-11-03");
}

#[test]
fn a_refused_purchase_is_read_but_not_approved() {
    assert!(!read(&text("Rechazada")).unwrap().approved);
}

#[test]
fn says_what_is_missing() {
    let full = text("Aprobada");
    assert_eq!(
        read(&full.replace("terminada en 0042", "")),
        Err("no card number".into())
    );
    assert_eq!(read(&full.replace("USD 1,234.5", "")), Err("no amount".into()));
    assert_eq!(
        read(&full.replace("2026/11/03-23:41:17", "")),
        Err("no date and time".into())
    );
    assert_eq!(
        read(&full.replace("2026/11/03", "2026/13/03")),
        Err("no date and time".into())
    );
}
