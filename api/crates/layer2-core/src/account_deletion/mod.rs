//! Ordered, durable erasure of a personal account.
mod memory;
mod model;
mod service;
mod standing;
mod types;
mod worker;
pub use cma_access::account_standing::{AccountStanding, OpeningAccountStanding};
pub use memory::MemoryAccountDeletionStore;
pub use model::AccountDeletion;
pub use service::{AccountDeletionService, AccountDeletionStore, AccountErasureEffects};
pub use standing::AvailableAccounts;
pub use types::*;
pub use worker::{AccountErasureWorker, ErasureTick};
#[cfg(test)]
mod lease_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod service_tests;
