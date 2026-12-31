//! Shared BSON record and MongoDB topology adapters for Sandbox storage.

pub mod admission_attempts;
pub mod admission_names;
pub mod admission_replay;
pub mod agent_operation;
pub mod agent_records;
pub mod agent_save;
pub mod event_append;
pub mod event_reads;
pub mod event_records;
mod event_retry;
pub mod event_rules;
pub mod exclusive_sessions;
pub mod executing_home_recovery;
pub mod failed_admission;
pub mod image_update_dispatch;
pub mod inactivity_activity;
pub mod inactivity_certification;
pub mod inactivity_log_budget;
pub mod inactivity_precheck;
pub mod legacy_sessions;
pub mod maintenance_reconciliation;
pub mod open_reply_loss;
pub mod operation_readback;
pub mod receiver_incarnation_readback;
pub mod records;
pub mod reopen_futures;
pub mod reopen_history;
pub mod reopen_receipt;
pub mod reopen_snapshot;
pub mod reopen_source;
pub mod retirement_child_close;
pub mod retirement_child_fence;
pub mod retirement_child_writes;
pub mod retirement_credential_marker;
pub mod retirement_log_tail;
pub mod retirement_parent_custody;
pub mod retirement_prefetch;
pub mod retirement_receipt;
pub mod retirement_terminal_log;
pub mod runtime_cutover;
pub mod runtime_loss;
pub mod runtime_route;
pub mod runtime_selection;
pub mod sandbox_records;
pub mod startup_containment;
mod topology;
pub mod unpublished_recovery_admission;

pub use executing_home_recovery::V2ExecutingHomeRecovery;
pub use records::{
    i64_field_matches, nullable, read_record, record_bson, require_version, signed,
    string_field_matches, unsigned,
};
pub use topology::require_transaction_topology;

pub mod desktop_lease_evidence;
pub use crate::core_store::SANDBOX_SESSIONS;
