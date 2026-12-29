//! Legacy composition for account erasure and account standing.
mod service;
mod standing;

pub use cma_account::deletion::*;
pub use service::AccountDeletionService;
pub use standing::{AccountStanding, AvailableAccounts, OpeningAccountStanding};

#[cfg(test)]
mod service_tests;
