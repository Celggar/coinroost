//! Bank profiles: how to read one bank's export, declared as data in `spec/profiles/*.toml`.

use serde::Deserialize;

use crate::date::DateFormat;
use crate::text::Encoding;

/// The file format of an export.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileFormat {
    Csv,
    Xlsx,
    Pdf,
}

/// Candidate names for each column, compared folded (no accents, no case) and, failing an exact match, by
/// containment. A profile reads either one signed `amount` column or separate `debit` and `credit`
/// columns; when it declares both, each file uses the scheme its columns support, debit/credit first.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Columns {
    #[serde(default)]
    pub date: Vec<String>,
    #[serde(default)]
    pub description: Vec<String>,
    #[serde(default)]
    pub amount: Vec<String>,
    #[serde(default)]
    pub debit: Vec<String>,
    #[serde(default)]
    pub credit: Vec<String>,
    /// The running balance the bank prints after each movement, kept to check that no movement is missing.
    #[serde(default)]
    pub balance: Vec<String>,
    /// The bank's own reference for the movement. Leave it out when the bank prints the same value on every row.
    #[serde(default)]
    pub reference: Vec<String>,
    /// The bank's own code for the kind of movement, kept as printed.
    #[serde(default)]
    pub type_code: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Amounts {
    /// Decimal separator as printed by the bank.
    pub decimal: String,
    /// Thousands separator, removed before parsing.
    pub thousands: String,
    /// `amount = credit + debit_sign × debit`: `-1` when debits are printed as positive magnitudes, `1`
    /// when the export already prints them negative.
    #[serde(default = "minus_one")]
    pub debit_sign: i8,
    /// Card statements print purchases positive; this flips them so money leaving is negative.
    #[serde(default)]
    pub invert_sign: bool,
}

fn minus_one() -> i8 {
    -1
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Csv {
    pub encoding: Encoding,
    pub delimiter: char,
    /// Ignore spaces right after each delimiter.
    #[serde(default)]
    pub skip_initial_space: bool,
    /// Text on the header line of the transactions table, for files with several sections. The table runs
    /// until the first blank line (or a line holding only delimiters and spaces).
    #[serde(default)]
    pub section_start: Option<String>,
    /// Text on the first line after the table, for files where no blank line closes it.
    #[serde(default)]
    pub section_end: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Xlsx {
    /// Text in a cell of the header row, for sheets with metadata rows above the table. Without it, or when
    /// no row contains it, the first row is the header.
    #[serde(default)]
    pub header_marker: Option<String>,
}

/// How a PDF statement becomes rows. Patterns match from the start of the text.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "strategy", rename_all = "lowercase", deny_unknown_fields)]
pub enum Pdf {
    /// One transaction per text line, split into fields by a regular expression. Columns are named after
    /// the groups unless the profile lists others.
    Lines {
        /// A line that starts a transaction. Such a line that does not match `row` is reported, not dropped.
        row_start: String,
        /// Named groups become columns: `date`, `description`, and `amount` or `debit`/`credit`.
        row: String,
    },
    /// The cells of the tables drawn with ruling lines, for descriptions that span several lines.
    Tables {
        /// Text of a header cell (folded, whole cell): the first row that has it names the columns.
        header: String,
        /// Matches the first cell of a transaction row; other rows are left out.
        row_start: String,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dates {
    /// Tried in order; the first is the bank's canonical format.
    pub formats: Vec<String>,
}

/// Text that identifies the format in a file's header (see [`crate::detect`]).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detect {
    /// Every entry must appear, folded, in the header text.
    #[serde(default)]
    pub all: Vec<String>,
}

/// One bank export format.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// Stable identifier of the format, such as `bac-account`.
    pub id: String,
    pub name: String,
    pub format: FileFormat,
    /// ISO 4217 code.
    pub currency: String,
    /// The kind of account its statements come from, when the format reads only one (`credit_card` for a card's
    /// statement); a form for a new account starts with it.
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub detect: Detect,
    #[serde(default)]
    pub columns: Columns,
    pub amounts: Amounts,
    pub dates: Dates,
    #[serde(default)]
    pub csv: Option<Csv>,
    #[serde(default)]
    pub xlsx: Option<Xlsx>,
    #[serde(default)]
    pub pdf: Option<Pdf>,
    /// Where a card statement prints its summary; read from CSV files and PDF text lines.
    #[serde(default)]
    pub statement: Option<StatementFields>,
}

/// Where each part of a statement's summary is printed. Only the cut date is required.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatementFields {
    pub cut_date: Locator,
    #[serde(default)]
    pub number: Option<Locator>,
    #[serde(default)]
    pub minimum: Option<Locator>,
    #[serde(default)]
    pub minimum_due: Option<Locator>,
    #[serde(default)]
    pub cash: Option<Locator>,
    #[serde(default)]
    pub cash_due: Option<Locator>,
    #[serde(default)]
    pub previous_balance: Option<Locator>,
    #[serde(default)]
    pub closing_balance: Option<Locator>,
    /// Patterns whose first group is the last four digits of a card or account number the statement prints; every
    /// match counts, in the order printed.
    #[serde(default)]
    pub last4: Vec<String>,
    /// The statement checks itself: the previous balance plus the movements must give the closing balance.
    #[serde(default)]
    pub check: bool,
}

/// How one statement field is found; texts are compared in their folded form, first match only.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Locator {
    /// The cell under the first cell with this text.
    Below(String),
    /// The last filled cell of the first row with a cell of this text.
    Beside(String),
    /// What follows this text in the first cell that starts with it.
    After(String),
    /// The first group of this regular expression in the first record (its cells joined by a space) it matches.
    Pattern(String),
}

/// The profiles shipped with the library, one per file in `spec/profiles/`.
const BUILTIN: &[&str] = &[
    include_str!("../../../spec/profiles/bac-account.toml"),
    include_str!("../../../spec/profiles/bac-card.toml"),
    include_str!("../../../spec/profiles/bac-card-pdf.toml"),
    include_str!("../../../spec/profiles/bg-account.toml"),
    include_str!("../../../spec/profiles/bg-christmas-savings.toml"),
    include_str!("../../../spec/profiles/coopeduc.toml"),
];

impl Profile {
    pub fn from_toml(text: &str) -> Result<Profile, String> {
        let profile: Profile = toml::from_str(text).map_err(|e| e.to_string())?;
        profile.validate()?;
        Ok(profile)
    }

    /// Every built-in profile.
    ///
    /// # Panics
    ///
    /// Never at run time: the built-in profiles are checked by the test suite.
    pub fn builtin() -> Vec<Profile> {
        BUILTIN
            .iter()
            .map(|text| Profile::from_toml(text).expect("built-in profile is valid"))
            .collect()
    }

    /// A built-in profile by id.
    pub fn find(id: &str) -> Option<Profile> {
        Profile::builtin().into_iter().find(|p| p.id == id)
    }

    pub(crate) fn date_formats(&self) -> Result<Vec<DateFormat>, String> {
        self.dates.formats.iter().map(|f| DateFormat::new(f)).collect()
    }

    fn validate(&self) -> Result<(), String> {
        if self.dates.formats.is_empty() {
            return Err(format!("{}: at least one date format is required", self.id));
        }
        self.date_formats()?;
        if !matches!(self.amounts.debit_sign, -1 | 1) {
            return Err(format!("{}: debit_sign must be 1 or -1", self.id));
        }
        match self.format {
            FileFormat::Csv if self.csv.is_none() => Err(format!("{}: a csv profile needs [csv]", self.id)),
            FileFormat::Pdf if self.pdf.is_none() => Err(format!("{}: a pdf profile needs [pdf]", self.id)),
            FileFormat::Xlsx if self.csv.is_some() || self.pdf.is_some() => {
                Err(format!("{}: an xlsx profile takes only [xlsx]", self.id))
            }
            FileFormat::Xlsx | FileFormat::Pdf
                if self.statement.is_some() && !matches!(self.pdf, Some(Pdf::Lines { .. })) =>
            {
                Err(format!(
                    "{}: [statement] is read from csv files and pdf text lines only",
                    self.id
                ))
            }
            _ => self.statement.as_ref().map_or(Ok(()), |s| s.validate(&self.id)),
        }
    }
}

impl StatementFields {
    fn validate(&self, id: &str) -> Result<(), String> {
        let locators = [
            Some(&self.cut_date),
            self.number.as_ref(),
            self.minimum.as_ref(),
            self.minimum_due.as_ref(),
            self.cash.as_ref(),
            self.cash_due.as_ref(),
            self.previous_balance.as_ref(),
            self.closing_balance.as_ref(),
        ];
        let patterns = locators
            .into_iter()
            .flatten()
            .filter_map(|l| match l {
                Locator::Pattern(p) => Some(p),
                _ => None,
            })
            .chain(&self.last4);
        for pattern in patterns {
            let compiled = regex::Regex::new(pattern).map_err(|e| format!("{id}: {e}"))?;
            if compiled.captures_len() < 2 {
                return Err(format!("{id}: the pattern {pattern} needs a group"));
            }
        }
        if self.check && (self.previous_balance.is_none() || self.closing_balance.is_none()) {
            return Err(format!(
                "{id}: a statement that checks itself needs both balances"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Profile;

    #[test]
    fn every_builtin_profile_loads() {
        let ids: Vec<String> = Profile::builtin().into_iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            [
                "bac-account",
                "bac-card",
                "bac-card-pdf",
                "bg-account",
                "bg-christmas-savings",
                "coopeduc"
            ]
        );
    }

    #[test]
    fn a_pdf_strategy_takes_only_its_own_settings() {
        let text = include_str!("../../../spec/profiles/coopeduc.toml");
        assert!(Profile::from_toml(&text.replace("[pdf]", "[pdf]\nheader = \"fecha\"")).is_err());
        let tables = text.replace("strategy = \"lines\"", "strategy = \"tables\"");
        assert!(Profile::from_toml(&tables).is_err());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let text =
            include_str!("../../../spec/profiles/bac-account.toml").replace("[amounts]", "[amounts]\nx = 1");
        assert!(Profile::from_toml(&text).is_err());
    }
}
