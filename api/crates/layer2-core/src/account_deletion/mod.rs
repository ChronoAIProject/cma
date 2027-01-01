//! Ordered, durable erasure of a personal account.
mod memory;
mod model;
mod recheck;
mod service;
mod standing;
mod types;
mod worker;
pub use cma_access::account_standing::{AccountStanding, OpeningAccountStanding};
pub use memory::MemoryAccountDeletionStore;
pub use model::{AccountDeletion, BlockedRecheckUpdate};
pub use recheck::{
    blocked_recheck, claim_effect_is_live, BlockedRecheck, ErasureBlock, ErasureFailureCode,
    RetirementObservation, BLOCKED_RECHECK_SECONDS,
};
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
