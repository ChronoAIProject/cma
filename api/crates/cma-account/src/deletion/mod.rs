//! Durable account deletion state and the erasure worker.
mod audit_wire;
mod memory;
mod model;
mod ports;
mod types;
mod work_wire;
mod worker;

pub use memory::MemoryAccountDeletionStore;
pub use model::AccountDeletion;
pub use ports::{AccountDeletionStore, AccountErasureEffects};
pub use types::*;
pub use worker::{AccountErasureWorker, ErasureTick};

#[cfg(test)]
mod lease_tests;
#[cfg(test)]
mod model_tests;
