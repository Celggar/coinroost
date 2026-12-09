//! Route handlers, one module per resource. Each module's `router()` registers its handlers together with their
//! entry in the API contract, so a route cannot exist without being in the contract.

pub mod accounts;
pub mod apply;
pub mod catalog;
pub mod coverage;
pub mod feedback;
pub mod first_account;
pub mod imports;
pub mod invites;
pub mod mail;
pub mod payroll;
pub mod payroll_export;
pub mod removal;
pub mod reports;
pub mod rules;
pub mod security;
pub mod session;
pub mod summary;
pub mod system;
pub mod transactions;
pub mod transfers;
