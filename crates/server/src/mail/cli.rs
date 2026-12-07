//! `coinroost-server mail …`: the bank-mail commands an operator runs.
//!
//! - `mail check` reads one message on standard input and prints the bank check's verdict on one line
//!   (`bank dkim <domain>`, `bank arc <domain>`, `not-bank <address>`, `failed <why>`); nothing is stored.
//! - `mail read` reads every kept message not read yet, and those waiting for an account.
//! - `mail ingest --household <id> <file.eml>…` keeps each file as if a mail router had delivered it, then reads
//!   them, in the order given: for replaying a mailbox into a test database.

use std::io::Read;

use sqlx::PgPool;
use uuid::Uuid;

use super::{bank, message_id, process};
use crate::import::file_hash;

/// `mail check`: needs no database.
pub async fn check() -> Result<(), String> {
    let mut raw = Vec::new();
    std::io::stdin()
        .read_to_end(&mut raw)
        .map_err(|e| format!("stdin: {e}"))?;
    let verdict = if raw.is_empty() {
        bank::Verdict::Refused("empty message".to_owned())
    } else {
        let authenticator = process::authenticator().map_err(|e| e.to_string())?;
        bank::check(&authenticator, &raw).await
    };
    println!("{}", verdict.line());
    Ok(())
}

/// `mail read` and `mail ingest`.
pub async fn run(db: &PgPool, args: &[&str]) -> Result<(), String> {
    let authenticator = process::authenticator().map_err(|e| e.to_string())?;
    match args {
        ["read"] => {
            let read = process::catch_up(db, &authenticator)
                .await
                .map_err(|e| e.to_string())?;
            println!("read {read}");
            Ok(())
        }
        ["ingest", "--household", id, files @ ..] => {
            let household = Uuid::parse_str(id).map_err(|e| format!("--household: {e}"))?;
            for file in files {
                let raw = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
                let id = message_id(&raw).unwrap_or_else(|| format!("sha256:{}", file_hash(&raw)));
                sqlx::query(
                    "insert into inbound_mail (household_id, message_id, raw) values ($1, $2, $3)
                     on conflict (household_id, message_id) do nothing",
                )
                .bind(household)
                .bind(&id)
                .bind(&raw)
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;
                process::catch_up(db, &authenticator)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            println!("ingested {}", files.len());
            Ok(())
        }
        _ => {
            Err("usage: coinroost-server mail check | read | ingest --household <id> <file.eml>…".to_owned())
        }
    }
}

/// Reads what was kept, in the background: after a delivery, at start-up, after an import that may have taught an
/// account its numbers. A failure is logged and left for the next reading.
pub fn read_in_background(db: PgPool) {
    tokio::spawn(async move {
        let outcome = match process::authenticator() {
            Ok(authenticator) => process::catch_up(&db, &authenticator).await.map(|_| ()),
            Err(e) => Err(e),
        };
        if let Err(e) = outcome {
            eprintln!("mail reading: {e}");
        }
    });
}
