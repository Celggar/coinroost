//! What a card statement says besides its movements: the cut date, the payments due and the balances, read from the
//! whole file (the header block above the movements and the summary below them) where the profile's `[statement]`
//! says.
//!
//! Amounts are kept as the statement prints them, so on a card what is owed is positive and a credit in the
//! holder's favour negative: the opposite of the ledger's sign for the card's account.

use crate::Transaction;
use crate::amount::Amount;
use crate::date::{DateFormat, parse_date};
use crate::normalize::parse_amount;
use crate::profile::{Locator, Profile, StatementFields};
use crate::text::{fold, strip};
use regex::Regex;

/// One statement's summary. There is no statement without a cut date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    /// The bank's number for the statement, as printed.
    pub number: Option<String>,
    /// ISO date the statement was cut.
    pub cut_date: String,
    /// The minimum payment and the ISO date it is due.
    pub minimum: Option<Amount>,
    pub minimum_due: Option<String>,
    /// The payment that clears the statement (the bank's "cash payment") and the ISO date it is due.
    pub cash: Option<Amount>,
    pub cash_due: Option<String>,
    pub previous_balance: Option<Amount>,
    /// The balance on the cut date.
    pub closing_balance: Option<Amount>,
    /// The last four digits of the card and account numbers it prints, in order, each once.
    pub last4: Vec<String>,
    /// For a statement that checks itself: the closing balance minus the previous balance and the movements, as
    /// printed (zero when they agree). None when the profile asks for no check.
    pub difference: Option<Amount>,
}

/// Reads the statement's summary out of every record of the file. None when the profile reads none or the file has
/// no cut date where the profile says.
pub(crate) fn read(records: &[Vec<String>], profile: &Profile, formats: &[DateFormat]) -> Option<Statement> {
    let fields = profile.statement.as_ref()?;
    let text = |l: &Option<Locator>| l.as_ref().and_then(|l| find(records, l));
    let date = |l: &Option<Locator>| text(l).and_then(|v| parse_date(&v, formats));
    let amounts = &profile.amounts;
    let amount =
        |l: &Option<Locator>| text(l).and_then(|v| parse_amount(&v, &amounts.decimal, &amounts.thousands));
    let StatementFields {
        number,
        cut_date,
        minimum,
        minimum_due,
        cash,
        cash_due,
        previous_balance,
        closing_balance,
        last4,
        check: _,
    } = fields;
    Some(Statement {
        number: text(number),
        cut_date: find(records, cut_date).and_then(|v| parse_date(&v, formats))?,
        minimum: amount(minimum),
        minimum_due: date(minimum_due),
        cash: amount(cash),
        cash_due: date(cash_due),
        previous_balance: amount(previous_balance),
        closing_balance: amount(closing_balance),
        last4: numbers(records, last4),
        difference: None,
    })
}

/// Closing balance minus previous balance minus the movements, all as the statement prints them (a card prints what
/// is owed as positive, the opposite of the ledger's sign).
pub(crate) fn difference(statement: &Statement, rows: &[Transaction], profile: &Profile) -> Option<Amount> {
    let (previous, closing) = (statement.previous_balance?, statement.closing_balance?);
    let ledger = rows.iter().fold(Amount::ZERO, |sum, row| sum + row.amount);
    let printed = if profile.amounts.invert_sign {
        ledger.negate()
    } else {
        ledger
    };
    Some(closing + previous.negate() + printed.negate())
}

/// The first group of every match of the patterns, record by record, each value once.
fn numbers(records: &[Vec<String>], patterns: &[String]) -> Vec<String> {
    let patterns: Vec<Regex> = patterns.iter().filter_map(|p| Regex::new(p).ok()).collect();
    let mut found: Vec<String> = Vec::new();
    for record in records {
        let line = record.join(" ");
        for pattern in &patterns {
            for captures in pattern.captures_iter(&line) {
                if let Some(value) = captures.get(1).map(|m| m.as_str().to_owned())
                    && !found.contains(&value)
                {
                    found.push(value);
                }
            }
        }
    }
    found
}

/// The text a locator points at, from the first cell that matches it; cells are compared in their folded form.
fn find(records: &[Vec<String>], locator: &Locator) -> Option<String> {
    let value = match locator {
        Locator::Below(name) => {
            let name = fold(name);
            records.iter().enumerate().find_map(|(i, record)| {
                let column = record.iter().position(|cell| fold(cell) == name)?;
                Some(records.get(i + 1)?.get(column)?.clone())
            })
        }
        Locator::Beside(label) => {
            let label = fold(label);
            records.iter().find_map(|record| {
                let column = record.iter().position(|cell| fold(cell) == label)?;
                record[column + 1..]
                    .iter()
                    .rev()
                    .find(|cell| !strip(cell).is_empty())
                    .cloned()
            })
        }
        Locator::Pattern(pattern) => {
            let pattern = Regex::new(pattern).ok()?;
            records.iter().find_map(|record| {
                let line = record.join(" ");
                Some(pattern.captures(&line)?.get(1)?.as_str().to_owned())
            })
        }
        Locator::After(prefix) => {
            let prefix = fold(prefix);
            records
                .iter()
                .flatten()
                .find_map(|cell| fold(cell).strip_prefix(&prefix).map(str::to_owned))
        }
    }?;
    let value = strip(&value);
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Locator, find, numbers};

    fn records() -> Vec<Vec<String>> {
        [
            vec!["Name", "Date", "Due"],
            vec!["X", "03/05/2026", "19/05/2026"],
            vec!["Date", "", "Dollars"],
            vec!["", "Previous balance", "0.00", "-50.00", ""],
            vec!["", "NO. ESTADO DE CUENTA: 202605"],
        ]
        .into_iter()
        .map(|r| r.into_iter().map(str::to_owned).collect())
        .collect()
    }

    #[test]
    fn a_header_reads_the_cell_under_its_first_match() {
        // "Date" heads the movements too: the first one is the statement's.
        assert_eq!(
            find(&records(), &Locator::Below("date".into())).as_deref(),
            Some("03/05/2026")
        );
        assert_eq!(find(&records(), &Locator::Below("missing".into())), None);
    }

    #[test]
    fn a_label_reads_the_last_filled_cell_of_its_row() {
        let found = find(&records(), &Locator::Beside("PREVIOUS BALANCE".into()));
        assert_eq!(found.as_deref(), Some("-50.00"));
    }

    #[test]
    fn a_pattern_reads_its_first_group_from_the_first_matching_record() {
        let found = find(&records(), &Locator::Pattern(r"ESTADO DE CUENTA: (\d+)$".into()));
        assert_eq!(found.as_deref(), Some("202605"));
        // Cells are joined by a space, so a pattern can span them.
        let found = find(&records(), &Locator::Pattern(r"^X (\S+) ".into()));
        assert_eq!(found.as_deref(), Some("03/05/2026"));
        assert_eq!(find(&records(), &Locator::Pattern("(nowhere)".into())), None);
    }

    #[test]
    fn card_numbers_come_once_each_in_the_order_printed() {
        let lines: Vec<Vec<String>> = [
            "Account 1111-****-****-4321",
            "************8765",
            "************8765",
        ]
        .into_iter()
        .map(|l| vec![l.to_owned()])
        .collect();
        let patterns = [r"-(\d{4})$".to_owned(), r"^\*{12}(\d{4})$".to_owned()];
        assert_eq!(numbers(&lines, &patterns), ["4321", "8765"]);
    }

    #[test]
    fn a_prefix_reads_what_follows_it() {
        let found = find(&records(), &Locator::After("no. estado de cuenta:".into()));
        assert_eq!(found.as_deref(), Some("202605"));
    }
}
