//! The JSON form of a normalization, shared by the command line and the fixture tests.

use serde_json::{Value, json};

use crate::{Normalization, RowProblem};

impl Normalization {
    /// Transactions with the amount as written and in minor units, error rows, and the counts.
    pub fn to_json(&self) -> Value {
        let transactions: Vec<Value> = self
            .transactions
            .iter()
            .map(|t| {
                let mut row = json!({
                    "date": t.date,
                    "amount": t.amount.to_string(),
                    "amount_minor": t.amount.minor_units(),
                    "description": t.description,
                    "external_id": t.external_id,
                });
                // The bank's own fields appear only when the bank printed them.
                if let Some(balance) = t.bank.balance {
                    row["balance"] = json!(balance.to_string());
                    row["balance_minor"] = json!(balance.minor_units());
                }
                if let Some(reference) = &t.bank.reference {
                    row["reference"] = json!(reference);
                }
                if let Some(code) = &t.bank.type_code {
                    row["type_code"] = json!(code);
                }
                row
            })
            .collect();
        let errors: Vec<Value> = self
            .errors
            .iter()
            .map(|e| {
                let problem = match &e.problem {
                    RowProblem::UnreadableDate(value) => format!("unreadable date: {value}"),
                    RowProblem::UnreadableAmount => "unreadable amount".to_owned(),
                };
                json!({ "row": e.row, "problem": problem })
            })
            .collect();
        let mut report = json!({
            "fatal": null,
            "rows": self.summary.rows,
            "structural": self.summary.structural,
            "ambiguities": self.ambiguities.len(),
            "transactions": transactions,
            "errors": errors,
        });
        if let Some(chain) = &self.chain {
            let breaks: Vec<Value> = chain
                .breaks
                .iter()
                .map(|&i| json!([self.transactions[i].date, self.transactions[i + 1].date]))
                .collect();
            report["chain"] = json!({
                "newest_first": chain.newest_first,
                "links": chain.links,
                "breaks": breaks,
            });
        }
        if let Some(statement) = &self.statement {
            report["statement"] = statement_json(statement);
        }
        report
    }
}

fn statement_json(statement: &crate::Statement) -> Value {
    let minor = |a: Option<crate::Amount>| a.map(crate::Amount::minor_units);
    json!({
        "number": statement.number,
        "cut_date": statement.cut_date,
        "minimum_minor": minor(statement.minimum),
        "minimum_due": statement.minimum_due,
        "cash_minor": minor(statement.cash),
        "cash_due": statement.cash_due,
        "previous_balance_minor": minor(statement.previous_balance),
        "closing_balance_minor": minor(statement.closing_balance),
        "last4": statement.last4,
        "difference_minor": minor(statement.difference),
    })
}
