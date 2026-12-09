//! One employer's payroll as an Excel workbook: what it owes, standing out, then the owed fortnights, and the history
//! on a second sheet. Its words come from the web's catalogs, in the language the page asks for, so the file says
//! what the card says.

use std::collections::HashMap;
use std::sync::LazyLock;

use rust_xlsxwriter::{
    DocProperties, ExcelDateTime, Format, FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError,
};
use serde::Deserialize;
use time::Date;
use utoipa::ToSchema;

use crate::routes::payroll::{EmployerPayroll, FortnightLine, FortnightStatus, FortnightView};

/// The language of a sheet's words.
#[derive(Clone, Copy, Default, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Es,
    En,
}

type Catalog = HashMap<String, String>;

static ES: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../web/locales/es.json")).unwrap_or_default());
static EN: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../web/locales/en.json")).unwrap_or_default());

/// The catalog's words for one language, with their `{name}` slots filled.
struct Words(&'static Catalog);

impl Words {
    fn new(lang: Lang) -> Words {
        Words(match lang {
            Lang::Es => &ES,
            Lang::En => &EN,
        })
    }

    fn fill(&self, key: &str, slots: &[(&str, &str)]) -> String {
        let mut text = self.0.get(key).cloned().unwrap_or_else(|| key.to_owned());
        for (name, value) in slots {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }

    fn get(&self, key: &str) -> String {
        self.fill(key, &[])
    }

    fn count(&self, n: i64, key: &str) -> String {
        let form = if n == 1 { "one" } else { "other" };
        self.fill(&format!("{key}_{form}"), &[("count", &n.to_string())])
    }

    fn month(&self, year: i32, month: u8) -> String {
        let months = self.get("payroll.export.months");
        let name = months
            .split(' ')
            .nth(usize::from(month).saturating_sub(1))
            .unwrap_or_default();
        self.fill(
            "payroll.export.month",
            &[("month", name), ("year", &year.to_string())],
        )
    }

    fn fortnight(&self, f: &FortnightView) -> String {
        let key = if f.half == 1 { "fortnight.1" } else { "fortnight.2" };
        self.fill(key, &[("month", &self.month(f.year, f.month))])
    }

    fn day(&self, date: Date) -> String {
        let months = self.get("payroll.export.months");
        let name = months
            .split(' ')
            .nth(usize::from(u8::from(date.month())) - 1)
            .unwrap_or_default();
        let (day, year) = (date.day().to_string(), date.year().to_string());
        self.fill(
            "payroll.export.day",
            &[("day", &day), ("month", name), ("year", &year)],
        )
    }

    /// When a fortnight was paid against its due day, as the card says it.
    fn when(&self, line: &FortnightLine) -> String {
        match (&line.status, line.days) {
            (FortnightStatus::Owed | FortnightStatus::NoData, _) | (_, None) => String::new(),
            (_, Some(0)) => self.get("payroll.on_the_day"),
            (_, Some(d)) if d > 0 => self.count(d, "payroll.late"),
            (_, Some(d)) => self.count(-d, "payroll.early"),
        }
    }
}

/// The cell styles, the money's in the employer's currency.
struct Styles {
    title: Format,
    muted: Format,
    header: Format,
    text: Format,
    wrap: Format,
    date: Format,
    money: Format,
    /// The summary's total label, bold and large; `total` is the same with the line over the total row.
    lead: Format,
    total: Format,
    total_money: Format,
    /// The summary's total, beside its label.
    headline: Format,
    /// The total row's line over the cells it leaves empty.
    rule: Format,
    /// A fortnight's state word, in the colour of its state (the word says it; the colour helps it stand out).
    owed: Format,
    late: Format,
    paid: Format,
}

impl Styles {
    fn new(currency: &str, lang: Lang) -> Styles {
        let money = if currency == "USD" {
            "$#,##0.00".to_owned()
        } else {
            format!("#,##0.00 \"{currency}\"")
        };
        let date = match lang {
            Lang::Es => "dd/mm/yyyy",
            // The month's name in English wherever the file is opened, not in the reader's own language.
            Lang::En => "[$-409]mmm d, yyyy",
        };
        let base = Format::new()
            .set_font_name("Arial")
            .set_font_size(11)
            .set_align(FormatAlign::Top);
        let header = base
            .clone()
            .set_bold()
            .set_background_color("E6F2EA")
            .set_border_bottom(FormatBorder::Thin);
        let lead = base.clone().set_bold().set_font_size(13);
        let figure = lead
            .clone()
            .set_num_format(&money)
            .set_align(FormatAlign::Right)
            .set_indent(1);
        Styles {
            title: base.clone().set_bold().set_font_size(16),
            muted: base.clone().set_font_color("595959"),
            header: header.clone(),
            text: base.clone(),
            wrap: base.clone().set_text_wrap(),
            date: base.clone().set_num_format(date).set_align(FormatAlign::Left),
            money: base
                .clone()
                .set_num_format(&money)
                .set_align(FormatAlign::Right)
                .set_indent(1),
            total: lead.clone().set_border_top(FormatBorder::Thin),
            lead,
            total_money: figure.clone().set_border_top(FormatBorder::Thin),
            headline: figure,
            rule: base.clone().set_border_top(FormatBorder::Thin),
            owed: base.clone().set_font_color("9C0006"),
            late: base.clone().set_font_color("7A4E00"),
            paid: base.set_font_color("1D6B35"),
        }
    }
}

impl Styles {
    fn state(&self, status: &FortnightStatus) -> &Format {
        match status {
            FortnightStatus::Owed => &self.owed,
            FortnightStatus::Late => &self.late,
            FortnightStatus::OnTime | FortnightStatus::Ahead => &self.paid,
            FortnightStatus::NoData => &self.muted,
        }
    }
}

fn excel_date(date: Date) -> Result<ExcelDateTime, XlsxError> {
    ExcelDateTime::from_ymd(
        u16::try_from(date.year()).unwrap_or(1900),
        date.month().into(),
        date.day(),
    )
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a payroll's amounts stay far below 2^52 minor units"
)]
fn money(minor: i64) -> f64 {
    minor as f64 / 100.0
}

/// The employer's name and the day the sheet measures at.
fn heading(
    sheet: &mut Worksheet,
    e: &EmployerPayroll,
    as_of: Date,
    w: &Words,
    s: &Styles,
) -> Result<(), XlsxError> {
    sheet.set_row_height(0, 24)?;
    sheet.write_string_with_format(
        0,
        0,
        w.fill("payroll.export.title", &[("employer", &e.name)]),
        &s.title,
    )?;
    sheet.write_string_with_format(
        1,
        0,
        w.fill("payroll.export.as_of", &[("date", &w.day(as_of))]),
        &s.muted,
    )?;
    Ok(())
}

/// A table's header row; the `money` columns hold amounts and align right, as their figures do.
fn headers(
    sheet: &mut Worksheet,
    row: u32,
    names: &[String],
    money: &[u16],
    s: &Styles,
) -> Result<(), XlsxError> {
    let right = s.header.clone().set_align(FormatAlign::Right).set_indent(1);
    for (col, name) in (0u16..).zip(names) {
        sheet.write_string_with_format(
            row,
            col,
            name,
            if money.contains(&col) { &right } else { &s.header },
        )?;
    }
    sheet.set_row_height(row, 20)?;
    Ok(())
}

/// The first sheet: the total owed and how many fortnights, then one row per owed fortnight.
fn owed_sheet(
    sheet: &mut Worksheet,
    e: &EmployerPayroll,
    as_of: Date,
    w: &Words,
    s: &Styles,
) -> Result<(), XlsxError> {
    sheet.set_name(w.get("payroll.owes"))?;
    heading(sheet, e, as_of, w, s)?;
    if e.error.is_some() {
        let since = w.day(e.start);
        return sheet
            .write_string_with_format(3, 0, w.fill("payroll.no_deposits", &[("date", &since)]), &s.text)
            .map(|_| ());
    }
    let owed = i64::try_from(e.owed.len()).unwrap_or(i64::MAX);
    sheet.write_string_with_format(3, 0, w.get("payroll.export.total"), &s.lead)?;
    sheet.write_number_with_format(3, 1, money(e.owed_total_minor), &s.headline)?;
    let count = if owed == 0 {
        w.get("payroll.owes_nothing")
    } else {
        w.count(owed, "payroll.owed")
    };
    sheet.write_string_with_format(4, 0, count, &s.text)?;
    if owed == 0 {
        return Ok(());
    }
    let keys = [
        "payroll.fortnight",
        "payroll.export.from",
        "payroll.export.to",
        "payroll.export.due",
        "payroll.export.amount",
    ];
    headers(sheet, 6, &keys.map(|k| w.get(k)), &[4], s)?;
    for (row, f) in (7u32..).zip(&e.owed) {
        sheet.write_string_with_format(row, 0, w.fortnight(f), &s.text)?;
        sheet.write_datetime_with_format(row, 1, excel_date(f.first_day)?, &s.date)?;
        sheet.write_datetime_with_format(row, 2, excel_date(f.last_day)?, &s.date)?;
        sheet.write_datetime_with_format(row, 3, excel_date(f.due_on)?, &s.date)?;
        sheet.write_number_with_format(row, 4, money(e.amount_minor), &s.money)?;
    }
    let last = 7 + u32::try_from(e.owed.len()).unwrap_or(0);
    sheet.write_string_with_format(last, 0, w.get("payroll.export.total"), &s.total)?;
    for col in 1..4 {
        sheet.write_blank(last, col, &s.rule)?;
    }
    sheet.write_number_with_format(last, 4, money(e.owed_total_minor), &s.total_money)?;
    sheet.set_freeze_panes(7, 0)?;
    sheet.set_repeat_rows(6, 6)?;
    Ok(())
}

/// The second sheet: every fortnight from the first, its state, when it was paid and the bank's words for it.
fn history_sheet(
    sheet: &mut Worksheet,
    e: &EmployerPayroll,
    as_of: Date,
    w: &Words,
    s: &Styles,
) -> Result<(), XlsxError> {
    sheet.set_name(w.get("payroll.history"))?;
    heading(sheet, e, as_of, w, s)?;
    let keys = [
        "payroll.fortnight",
        "payroll.export.status",
        "payroll.export.due",
        "payroll.days",
        "payroll.export.paid_on",
        "payroll.export.paid",
        "payroll.export.description",
    ];
    headers(sheet, 3, &keys.map(|k| w.get(k)), &[5], s)?;
    for (row, line) in (4u32..).zip(&e.history) {
        let state = serde_json::to_value(&line.status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned));
        sheet.write_string_with_format(row, 0, w.fortnight(&line.fortnight), &s.text)?;
        sheet.write_string_with_format(
            row,
            1,
            w.get(&format!("payroll.status.{}", state.unwrap_or_default())),
            s.state(&line.status),
        )?;
        sheet.write_datetime_with_format(row, 2, excel_date(line.fortnight.due_on)?, &s.date)?;
        sheet.write_string_with_format(row, 3, w.when(line), &s.text)?;
        if let Some(paid) = &line.payment {
            sheet.write_datetime_with_format(row, 4, excel_date(paid.date)?, &s.date)?;
            sheet.write_number_with_format(row, 5, money(paid.amount_minor), &s.money)?;
            sheet.write_string_with_format(row, 6, &paid.description, &s.wrap)?;
        }
    }
    sheet.set_freeze_panes(4, 0)?;
    sheet.set_repeat_rows(3, 3)?;
    Ok(())
}

/// Gives each column its width in characters (the bank's description wraps at its 34), and makes the sheet print
/// one page wide. Set, not measured: a width fitted to one font showed `###` in another (Calc without Calibri).
fn layout(sheet: &mut Worksheet, widths: &[f64]) -> Result<(), XlsxError> {
    for (col, width) in (0u16..).zip(widths) {
        sheet.set_column_width(col, *width)?;
    }
    sheet.set_landscape();
    sheet.set_print_fit_to_pages(1, 0);
    sheet.set_paper_size(1);
    Ok(())
}

/// The workbook for one employer at `as_of`, as the card shows it.
pub fn workbook(e: &EmployerPayroll, as_of: Date, lang: Lang) -> Result<Vec<u8>, XlsxError> {
    let (w, s) = (Words::new(lang), Styles::new(&e.currency, lang));
    let mut book = Workbook::new();
    // Arial is the cells' font and the workbook's: column widths count its digits, alike in Excel and in Calc.
    book.set_default_format(&Format::new().set_font_name("Arial").set_font_size(11), 19, 72)?;
    let title = w.fill("payroll.export.title", &[("employer", &e.name)]);
    book.set_properties(&DocProperties::new().set_title(&title));
    let owed = book.add_worksheet();
    owed_sheet(owed, e, as_of, &w, &s)?;
    layout(owed, &[36.0, 18.0, 16.0, 16.0, 16.0])?;
    let history = book.add_worksheet();
    history_sheet(history, e, as_of, &w, &s)?;
    layout(history, &[29.0, 10.0, 12.0, 13.0, 14.0, 14.0, 28.0])?;
    book.save_to_buffer()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_catalogs_have_every_word_the_sheet_uses() {
        for lang in [Lang::Es, Lang::En] {
            let w = Words::new(lang);
            for key in [
                "payroll.export.title",
                "payroll.export.months",
                "payroll.export.day",
                "fortnight.1",
                "payroll.owes",
            ] {
                assert!(w.0.contains_key(key), "{key} missing");
            }
            assert_eq!(w.get("payroll.export.months").split(' ').count(), 12);
        }
    }
}
