//! Legacy composition for account erasure and account standing.
mod service;
mod standing;

pub use cma_access::account_standing::{
    AccountDeletionError, AccountStanding, OpeningAccountStanding,
};
pub use cma_account::deletion::AccountDeletionError as ReceiptStoreError;
pub use cma_account::deletion::*;
pub use service::AccountDeletionService;
pub use standing::AvailableAccounts;

#[cfg(test)]
mod service_tests;
