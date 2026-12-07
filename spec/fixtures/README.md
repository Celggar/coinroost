# Fixtures

One folder per case. Each holds:

- `input.*` — a synthetic export with the real file's structure. Every name, reference and amount is invented.
- `expected.json` — the reference output for that input: `profile` (an id from `spec/profiles/`), `namespace`
  (the account key that goes into `external_id`), `input`, and `result` with the transactions (amount as
  written and in minor units, description, `external_id`; the running `balance`, the bank's `reference` and
  `type_code` only when the profile reads them), the error rows, the row counts and, when the file prints
  balances, the `chain`: whether the file lists the newest row first, how many neighbouring rows' balances follow
  from one another (`links`) and the date pairs where they do not (`breaks`, a movement missing there).

Every implementation of the normalizer must reproduce `result` exactly; `crates/normalizer/tests/fixtures.rs`
checks the Rust one. Generated inputs keep their generator next to them (`coopeduc/make_input.py` writes
both Coopeduc cases, `bac-card-pdf/make_input.py` both BAC card PDFs, `bg-account/make_input.py` both Banco General workbooks). `bg-christmas-savings/make_input.py`
also draws the same statement in other ways (rules as rectangles, thin fills, one path, scaled, rotated, rules
that stop short); every drawing must give the same table.

| Folder | What it pins down |
|---|---|
| `bac-account` | Three-section CSV, windows-1252, quoted thousands, padded descriptions, equal rows on one day, an unreadable date (the row it leaves out breaks the balance chain there), the bank's reference and code |
| `coopeduc` | One transaction per PDF text line, the table header on every page, a line without amounts |
| `coopeduc-word-gap` | Words separated by narrow `TJ` offsets instead of spaces: they join into one word, as in the reference |
| `bac-card-pdf` | The card statement PDF the bank mails: dates with a month name and a one-digit day, the reference, credits with a trailing minus, an amount with no leading zero, thousands, equal purchases on one day, a summary whose two columns share lines, the detail running onto a second page; the statement's balances, card numbers and its own check (`difference_minor` 0) |
| `bac-card-pdf-drop-line` | The same statement with the last purchase's amount unreadable: one error row, and the check says by how much the movements fall short (`difference_minor`) |
| `bac-alert` | Not a profile case: the plain text of a BAC purchase alert with `{last4}`, `{merchant}`, `{amount}`, `{when}` and `{state}` to fill in, read by the server's alert tests |
| `bac-card` | Card CSV with a header block and a summary block, a masked card number, purchases positive (sign inverted), rows without a date, quoted amounts, equal purchases on one day |
| `bg-account` | XLSX with seven metadata rows above the header, one signed `Monto`, dates and numbers both as text and as cells, a blank row, the same export time on rows of different days (only the date is kept), newest row first, a balance that does not follow (a break) |
| `bg-account-debit-credit` | The same account in the accounting layout: `Débito` already negative and `Crédito`, the bank's `Transacción` code |
| `bg-christmas-savings` | PDF table drawn with ruling lines: descriptions over several lines in one cell, Spanish month dates, a signed `Monto` with a dollar sign, the header repeated on the second page, an opening balance with a merged cell, an impossible date and an empty amount |
