//! Whether a kept message really comes from a bank Coinroost reads, before anything in it becomes money.
//!
//! A message is the bank's when its `From` address is one of [`SENDERS`] and either:
//!
//! - a DKIM signature (RFC 6376) verifies for that address's domain or a parent of it (DMARC's relaxed alignment,
//!   RFC 7489 §3.1.1), as a forwarded purchase alert keeps; or
//! - its ARC chain (RFC 8617) validates and a sealer Coinroost trusts ([`TRUSTED_SEALERS`]) recorded, in its
//!   ARC-Authentication-Results, `dmarc=pass` for that domain. Gmail's forwarding changes a statement so its own DKIM
//!   no longer verifies; Google checked it on arrival and sealed what it found.
//!
//! Anything else is refused: a sender that is not a bank, a bank address whose signatures do not verify (a forgery,
//! or a message changed on the way), or a seal from someone not trusted.

use mail_auth::{AuthenticatedMessage, DkimResult, MessageAuthenticator};

/// What a bank sends, and how Coinroost reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A purchase alert (BAC Panama's format).
    Alert,
    /// A card statement with its PDF attached, read with this normalizer profile.
    Statement { profile: &'static str },
}

/// The addresses banks send from. A new bank adds its address here with the kind of mail it sends.
pub const SENDERS: &[(&str, Kind)] = &[
    ("notificacion_pa@pa.bac.net", Kind::Alert),
    (
        "info@pa.baccredomatic.net",
        Kind::Statement {
            profile: "bac-card-pdf",
        },
    ),
];

/// Forwarders whose ARC seal is taken as their word on the original message's DMARC result.
pub const TRUSTED_SEALERS: &[&str] = &["google.com"];

/// What the check concluded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// From a bank: the kind of mail, the domain that proved it, and how.
    Bank { kind: Kind, domain: String, via: Via },
    /// Not from an address Coinroost reads (the address, when there is one).
    NotBank(Option<String>),
    /// From a bank's address, but nothing proves the bank sent it.
    Refused(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Dkim,
    Arc,
}

impl Verdict {
    /// One line for a person or a script: `bank dkim pa.example.com`, `not-bank sender@example.com`, `failed …`.
    pub fn line(&self) -> String {
        match self {
            Verdict::Bank { domain, via, .. } => {
                format!("bank {} {domain}", if *via == Via::Dkim { "dkim" } else { "arc" })
            }
            Verdict::NotBank(from) => format!("not-bank {}", from.as_deref().unwrap_or("(no sender)")),
            Verdict::Refused(why) => format!("failed {why}"),
        }
    }
}

/// What the signatures said, gathered from the message; [`decide`] reads only this.
#[derive(Debug, Default)]
pub struct Evidence {
    /// The `From` address, lowercased.
    pub from: Option<String>,
    /// The domain (`d=`) of every DKIM signature that verified.
    pub dkim_pass: Vec<String>,
    /// Whether the whole ARC chain validated.
    pub arc_pass: bool,
    /// Each ARC set's sealer (`d=` of its ARC-Seal) and its ARC-Authentication-Results text.
    pub arc_sets: Vec<(String, String)>,
}

/// Verifies the message's signatures (DNS lookups for the keys) and decides.
pub async fn check(authenticator: &MessageAuthenticator, raw: &[u8]) -> Verdict {
    let Some(message) = AuthenticatedMessage::parse(raw) else {
        return Verdict::Refused("the message cannot be read".to_owned());
    };
    let from = message.from_addresses().first().map(|a| a.to_ascii_lowercase());
    if from.as_deref().and_then(sender).is_none() {
        return Verdict::NotBank(from);
    }
    let dkim = authenticator.verify_dkim(&message).await;
    let arc = authenticator.verify_arc(&message).await;
    let evidence = Evidence {
        from,
        dkim_pass: dkim
            .iter()
            .filter(|o| o.result() == &DkimResult::Pass)
            .filter_map(|o| o.signature().map(|s| s.d.to_ascii_lowercase()))
            .collect(),
        arc_pass: arc.result() == &DkimResult::Pass,
        arc_sets: arc
            .chain()
            .iter()
            .map(|set| {
                let results = String::from_utf8_lossy(set.results.value).into_owned();
                (set.seal.header.d.to_ascii_lowercase(), results)
            })
            .collect(),
    };
    decide(&evidence)
}

/// The kind of mail an address sends, if it is a bank's.
pub fn sender(address: &str) -> Option<Kind> {
    SENDERS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(address))
        .map(|(_, kind)| *kind)
}

/// The verdict from the evidence alone (no network), so every rule is tested.
pub fn decide(evidence: &Evidence) -> Verdict {
    let Some(from) = evidence.from.as_deref() else {
        return Verdict::NotBank(None);
    };
    let Some(kind) = sender(from) else {
        return Verdict::NotBank(Some(from.to_owned()));
    };
    let domain = from.rsplit_once('@').map_or("", |(_, d)| d).to_owned();
    if evidence.dkim_pass.iter().any(|d| aligned(&domain, d)) {
        return Verdict::Bank {
            kind,
            domain,
            via: Via::Dkim,
        };
    }
    if evidence.arc_pass
        && evidence.arc_sets.iter().any(|(sealer, results)| {
            TRUSTED_SEALERS.contains(&sealer.as_str()) && dmarc_passed(results, &domain)
        })
    {
        return Verdict::Bank {
            kind,
            domain,
            via: Via::Arc,
        };
    }
    let why = if evidence.arc_sets.is_empty() {
        "no DKIM signature of the bank verifies"
    } else {
        "no DKIM signature of the bank verifies and no trusted ARC seal vouches for it"
    };
    Verdict::Refused(why.to_owned())
}

/// DMARC's relaxed alignment for the common case: the signing domain is the sender's domain or a parent of it.
fn aligned(from_domain: &str, signing: &str) -> bool {
    from_domain == signing
        || (signing.contains('.')
            && from_domain
                .strip_suffix(signing)
                .is_some_and(|rest| rest.ends_with('.')))
}

/// Whether ARC-Authentication-Results text records `dmarc=pass` for this domain (`header.from=` on the same entry).
fn dmarc_passed(results: &str, domain: &str) -> bool {
    results.split(';').any(|entry| {
        let mut words = entry.split_whitespace();
        words
            .next()
            .is_some_and(|first| first.eq_ignore_ascii_case("dmarc=pass"))
            && entry
                .split_whitespace()
                .any(|w| w.eq_ignore_ascii_case(&format!("header.from={domain}")))
    })
}

#[cfg(test)]
mod tests {
    use super::{Evidence, Kind, Verdict, Via, decide};

    const ALERT: &str = "notificacion_pa@pa.bac.net";
    const STATEMENT: &str = "info@pa.baccredomatic.net";

    fn from(address: &str) -> Evidence {
        Evidence {
            from: Some(address.to_owned()),
            ..Evidence::default()
        }
    }

    fn sealed(address: &str, sealer: &str, results: &str) -> Evidence {
        Evidence {
            arc_pass: true,
            arc_sets: vec![(sealer.to_owned(), results.to_owned())],
            ..from(address)
        }
    }

    #[test]
    fn an_alert_signed_by_its_domain_is_the_banks() {
        let evidence = Evidence {
            dkim_pass: vec!["amazonses.com".into(), "pa.bac.net".into()],
            ..from(ALERT)
        };
        assert_eq!(
            decide(&evidence),
            Verdict::Bank {
                kind: Kind::Alert,
                domain: "pa.bac.net".into(),
                via: Via::Dkim
            }
        );
    }

    #[test]
    fn a_parent_domain_signature_aligns_but_a_stranger_or_a_lookalike_does_not() {
        let parent = Evidence {
            dkim_pass: vec!["bac.net".into()],
            ..from(ALERT)
        };
        assert!(matches!(decide(&parent), Verdict::Bank { via: Via::Dkim, .. }));
        for other in ["amazonses.com", "evil-bac.net", "ac.net", "net"] {
            let evidence = Evidence {
                dkim_pass: vec![other.into()],
                ..from(ALERT)
            };
            assert!(matches!(decide(&evidence), Verdict::Refused(_)), "{other}");
        }
    }

    #[test]
    fn a_statement_google_vouches_for_is_the_banks() {
        let results = "i=1; mx.google.com; dkim=fail header.i=@pa.baccredomatic.net; \
                       dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=pa.baccredomatic.net";
        assert_eq!(
            decide(&sealed(STATEMENT, "google.com", results)),
            Verdict::Bank {
                kind: Kind::Statement {
                    profile: "bac-card-pdf"
                },
                domain: "pa.baccredomatic.net".into(),
                via: Via::Arc
            }
        );
    }

    #[test]
    fn a_seal_counts_only_when_trusted_valid_and_for_the_senders_domain() {
        let pass = "i=1; mx.google.com; dmarc=pass header.from=pa.baccredomatic.net";
        // Sealed by someone Coinroost does not trust.
        assert!(matches!(
            decide(&sealed(STATEMENT, "attacker.example", pass)),
            Verdict::Refused(_)
        ));
        // The chain does not validate.
        let broken = Evidence {
            arc_pass: false,
            ..sealed(STATEMENT, "google.com", pass)
        };
        assert!(matches!(decide(&broken), Verdict::Refused(_)));
        // DMARC passed for another domain, or did not pass.
        let other = "i=1; mx.google.com; dmarc=pass header.from=attacker.example";
        assert!(matches!(
            decide(&sealed(STATEMENT, "google.com", other)),
            Verdict::Refused(_)
        ));
        let failed = "i=1; mx.google.com; dmarc=fail header.from=pa.baccredomatic.net";
        assert!(matches!(
            decide(&sealed(STATEMENT, "google.com", failed)),
            Verdict::Refused(_)
        ));
        // `dmarc=pass` on one entry and the bank's domain on another one do not add up.
        let split = "i=1; mx.google.com; dmarc=pass header.from=attacker.example; spf=pass header.from=pa.baccredomatic.net";
        assert!(matches!(
            decide(&sealed(STATEMENT, "google.com", split)),
            Verdict::Refused(_)
        ));
    }

    #[test]
    fn other_senders_are_not_banks_whatever_they_carry() {
        let google = Evidence {
            dkim_pass: vec!["google.com".into()],
            ..from("forwarding-noreply@google.com")
        };
        assert_eq!(
            decide(&google),
            Verdict::NotBank(Some("forwarding-noreply@google.com".into()))
        );
        assert_eq!(decide(&Evidence::default()), Verdict::NotBank(None));
    }

    #[test]
    fn the_line_names_the_verdict_first() {
        let bank = Verdict::Bank {
            kind: Kind::Alert,
            domain: "pa.bac.net".into(),
            via: Via::Arc,
        };
        assert_eq!(bank.line(), "bank arc pa.bac.net");
        assert_eq!(Verdict::NotBank(None).line(), "not-bank (no sender)");
        assert!(Verdict::Refused("x".into()).line().starts_with("failed "));
    }
}
