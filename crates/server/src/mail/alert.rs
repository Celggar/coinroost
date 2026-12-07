//! A BAC Panama purchase alert: the bank's word that a card purchase was authorized, seconds after it happened.
//!
//! The plain-text part reads, one field per line: `… tarjeta <BRAND> terminada en <last 4>`, then under the merchant
//! and amount headers the merchant and `<currency> <amount>` (`USD 12`, `USD 12.5`, `USD 1,234.50`), the moment as
//! `YYYY/MM/DD-HH:MM:SS`, and under the kind and state headers the kind and the state (approved, or a refusal).
//! The clock is the bank's, six hours behind UTC all year (measured on 150 alerts against their mail's own time).

use coinroost_normalizer::Amount;
use time::macros::{format_description, offset};
use time::{OffsetDateTime, PrimitiveDateTime, UtcOffset};

/// The bank's clock in its alerts.
pub const ALERT_CLOCK: UtcOffset = offset!(-6);

/// The header printed above the kind and the state.
const STATE_HEADER: &str = "estado";
/// The state of a purchase that went through.
const APPROVED: &str = "aprobada";

/// What one alert says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    /// The card network as printed (`AMEX`, `VISA`).
    pub brand: String,
    /// The card's last four digits.
    pub last4: String,
    pub merchant: String,
    /// What was charged, positive, in `currency`.
    pub amount: Amount,
    pub currency: String,
    /// The moment of the authorization.
    pub authorized_at: OffsetDateTime,
    /// How the card was used, as printed (card present, internet, phone).
    pub kind: Option<String>,
    /// True when the state is approved; anything else did not go through.
    pub approved: bool,
}

impl Alert {
    /// The bank's own date for the purchase, as it will print it on the statement.
    pub fn date(&self) -> time::Date {
        self.authorized_at.to_offset(ALERT_CLOCK).date()
    }
}

/// Reads an alert out of the message's plain text, or says what is missing.
pub fn read(text: &str) -> Result<Alert, String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let (brand, last4) = lines.iter().find_map(|l| card(l)).ok_or("no card number")?;
    let (at, currency, amount) = lines
        .iter()
        .enumerate()
        .find_map(|(i, l)| money(l).map(|(c, a)| (i, c, a)))
        .ok_or("no amount")?;
    let merchant = at
        .checked_sub(1)
        .map(|i| lines[i])
        .filter(|m| !m.eq_ignore_ascii_case("monto"))
        .ok_or("no merchant")?;
    let authorized_at = lines.iter().find_map(|l| moment(l)).ok_or("no date and time")?;
    let state = lines
        .iter()
        .position(|l| l.eq_ignore_ascii_case(STATE_HEADER))
        .ok_or("no state")?;
    // Under the kind and state headers the two values follow in that order.
    let kind = lines.get(state + 1).map(|k| (*k).to_owned());
    let approved = lines
        .get(state + 2)
        .is_some_and(|s| s.eq_ignore_ascii_case(APPROVED));
    Ok(Alert {
        brand,
        last4,
        merchant: merchant.to_owned(),
        amount,
        currency,
        authorized_at,
        kind,
        approved,
    })
}

/// `… tarjeta AMEX terminada en 1234`.
fn card(line: &str) -> Option<(String, String)> {
    let lower = line.to_lowercase();
    let at = lower.find("tarjeta ")? + "tarjeta ".len();
    let (brand, tail) = line.get(at..)?.split_once(' ')?;
    let last4 = tail.strip_prefix("terminada en ")?.trim();
    (last4.len() == 4 && last4.bytes().all(|b| b.is_ascii_digit()))
        .then(|| (brand.to_owned(), last4.to_owned()))
}

/// `USD 12.5` alone on its line.
fn money(line: &str) -> Option<(String, Amount)> {
    let (currency, number) = line.split_once(' ')?;
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let number = number.trim().replace(',', "");
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    Some((currency.to_owned(), Amount::parse(&number)?))
}

/// `2026/11/03-14:41:17` on the bank's clock.
fn moment(line: &str) -> Option<OffsetDateTime> {
    let format = format_description!("[year]/[month]/[day]-[hour]:[minute]:[second]");
    let local = PrimitiveDateTime::parse(line, &format).ok()?;
    Some(local.assume_offset(ALERT_CLOCK))
}

#[cfg(test)]
mod tests;
