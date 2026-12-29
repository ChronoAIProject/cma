//! Agent Manager's Event Gateway integration.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(not(verus_keep_ghost))]
pub mod activity {
    pub mod audit_writer;
    pub mod policy;
    pub mod queue;
}
#[cfg(not(verus_keep_ghost))]
pub mod binding_documents;
#[cfg(not(verus_keep_ghost))]
pub mod channel_storage_retention;
#[cfg(not(verus_keep_ghost))]
pub mod cleanup_admission;
#[cfg(not(verus_keep_ghost))]
pub mod delegation;
#[cfg(not(verus_keep_ghost))]
pub mod gateway;
#[cfg(not(verus_keep_ghost))]
pub mod legacy_finalization;
mod rules;
#[cfg(verus_keep_ghost)]
pub use rules::*;
pub use rules::{continuation_status, ContinuationStatus};

mod response_text;
#[cfg(not(verus_keep_ghost))]
pub use response_text::response_text;

#[cfg(verus_keep_ghost)]
pub use response_text::*;
