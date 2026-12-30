//! Agent Manager's Event Gateway integration.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod activity {
    pub mod audit_route;
    pub mod audit_writer;
    pub mod policy;
    pub mod queue;
    pub mod request;
}
pub mod binding_diagnostics;
pub mod binding_documents;
pub mod binding_store;
pub mod bot_setup;
pub mod bot_worker;
pub mod channel_storage_retention;
pub mod channel_usage_records;
pub mod cleanup_admission;
pub mod delegation;
pub mod gateway;
pub mod legacy_finalization;
mod rules;
pub use rules::{continuation_status, ContinuationStatus};

mod response_rules;
mod response_text;
pub use response_text::response_text;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
