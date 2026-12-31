//! Shared BSON record and MongoDB topology adapters for Sandbox storage.

pub mod event_records;
mod event_retry;
pub mod event_rules;
pub mod executing_home_recovery;
pub mod inactivity_precheck;
pub mod image_update_dispatch;
pub mod open_reply_loss;
pub mod operation_readback;
pub mod receiver_incarnation_readback;
mod records;
pub mod reopen_receipt;
pub mod retirement_child_fence;
pub mod retirement_receipt;
mod topology;

pub use executing_home_recovery::V2ExecutingHomeRecovery;
pub use records::{
    i64_field_matches, nullable, read_record, record_bson, require_version, signed,
    string_field_matches, unsigned,
};
pub use topology::require_transaction_topology;

pub mod desktop_lease_evidence;
pub use crate::core_store::SANDBOX_SESSIONS;
