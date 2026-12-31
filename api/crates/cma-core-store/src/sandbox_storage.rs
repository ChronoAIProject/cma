//! Shared BSON record and MongoDB topology adapters for Sandbox storage.

pub mod admission_names;
pub mod admission_replay;
pub mod desktop_lease_evidence;
pub mod event_records;
mod event_retry;
pub mod event_rules;
pub mod exclusive_sessions;
pub mod executing_home_recovery;
pub mod failed_admission;
pub mod inactivity_precheck;
pub mod legacy_sessions;
pub mod operation_readback;
pub mod records;
pub mod retirement_child_fence;
pub mod retirement_credential_marker;
pub mod retirement_receipt;
mod topology;

pub use crate::core_store::{SANDBOX_CONTROLS, SANDBOX_EVENTS, SANDBOX_SESSIONS};
pub use executing_home_recovery::V2ExecutingHomeRecovery;
pub use records::{
    i64_field_matches, nullable, read_record, record_bson, require_version, signed,
    string_field_matches, unsigned,
};
pub use topology::require_transaction_topology;
