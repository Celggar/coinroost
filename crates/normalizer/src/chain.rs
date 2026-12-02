//! The running-balance check: whether the balances a bank prints on each row follow from one another.

use crate::{Amount, Transaction};

/// How the running balances of one file link up. Two rows next to each other link when the older row's balance
/// plus the newer row's amount is the newer row's balance; a pair that does not is a break, the mark of a
/// movement missing between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    /// The file lists the newest movement first, as Banco General does.
    pub newest_first: bool,
    pub links: usize,
    /// Breaks, each the index `i` of the pair `transactions[i]`, `transactions[i + 1]`.
    pub breaks: Vec<usize>,
}

impl Chain {
    /// Links in both directions over neighbouring rows that both carry a balance; the file's order is the one
    /// with more links. None when no row carries a balance.
    pub fn of(transactions: &[Transaction]) -> Option<Chain> {
        if transactions.iter().all(|t| t.bank.balance.is_none()) {
            return None;
        }
        let mut newest_first = (0, Vec::new());
        let mut oldest_first = (0, Vec::new());
        for (i, pair) in transactions.windows(2).enumerate() {
            let (Some(first), Some(second)) = (pair[0].bank.balance, pair[1].bank.balance) else {
                continue;
            };
            // Compared by value: the bank may print 10.5 on one row and 10.50 on the next.
            let same = |a: Amount, b: Amount| (a + b.negate()).is_zero();
            for (links, ok) in [
                (&mut newest_first, same(second + pair[0].amount, first)),
                (&mut oldest_first, same(first + pair[1].amount, second)),
            ] {
                if ok {
                    links.0 += 1;
                } else {
                    links.1.push(i);
                }
            }
        }
        let (newest, (links, breaks)) = if oldest_first.0 > newest_first.0 {
            (false, oldest_first)
        } else {
            (true, newest_first)
        };
        Some(Chain {
            newest_first: newest,
            links,
            breaks,
        })
    }

    /// The balance before the file's oldest movement, when that row carries one.
    pub fn opening(&self, transactions: &[Transaction]) -> Option<Amount> {
        let oldest = if self.newest_first {
            transactions.last()
        } else {
            transactions.first()
        }?;
        oldest.bank.balance.map(|b| b + oldest.amount.negate())
    }
}

#[cfg(test)]
mod tests {
    use super::Chain;
    use crate::normalize::parse_amount;
    use crate::{BankFields, Transaction};

    fn row(amount: &str, balance: Option<&str>) -> Transaction {
        let read = |text: &str| parse_amount(text, ".", ",").unwrap();
        Transaction {
            date: "2026-06-01".to_owned(),
            amount: read(amount),
            description: String::new(),
            external_id: String::new(),
            bank: BankFields {
                balance: balance.map(read),
                ..BankFields::default()
            },
        }
    }

    #[test]
    fn finds_the_order_the_bank_lists_rows_in() {
        let newest_first = [
            row("-8", Some("90")),
            row("50", Some("98")),
            row("-2", Some("48")),
        ];
        let chain = Chain::of(&newest_first).unwrap();
        assert!(chain.newest_first);
        assert_eq!((chain.links, chain.breaks.len()), (2, 0));
        assert_eq!(chain.opening(&newest_first), parse_amount("50", ".", ","));
        let oldest_first = [
            row("-2", Some("48")),
            row("50", Some("98")),
            row("-8", Some("90")),
        ];
        let chain = Chain::of(&oldest_first).unwrap();
        assert!(!chain.newest_first);
        assert_eq!((chain.links, chain.breaks.len()), (2, 0));
        assert_eq!(chain.opening(&oldest_first), parse_amount("50", ".", ","));
    }

    #[test]
    fn a_missing_movement_is_a_break_where_it_was() {
        // 98 -> 90 needs -8, but the row says -5: a movement of -3 is missing between them.
        let rows = [
            row("-5", Some("90")),
            row("50", Some("98")),
            row("-2", Some("48")),
        ];
        let chain = Chain::of(&rows).unwrap();
        assert_eq!(
            (chain.newest_first, chain.links, chain.breaks),
            (true, 1, vec![0])
        );
    }

    #[test]
    fn balances_compare_by_value_not_by_how_they_are_written() {
        let rows = [row("-0.5", Some("10.00")), row("10", Some("10.5"))];
        assert_eq!(Chain::of(&rows).unwrap().links, 1);
    }

    #[test]
    fn rows_without_a_balance_neither_link_nor_break() {
        assert_eq!(Chain::of(&[row("-8", None), row("5", None)]), None);
        let rows = [row("-8", Some("90")), row("5", None), row("-2", Some("48"))];
        let chain = Chain::of(&rows).unwrap();
        assert_eq!((chain.links, chain.breaks.len()), (0, 0));
    }
}
