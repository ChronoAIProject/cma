//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod access_audit;
pub mod account_deletion;
pub mod admission;
pub mod agent_access;
pub mod agent_access_records;
pub mod agent_input_idle;
pub mod agent_operation;
pub mod agent_operation_delivery;
pub mod agent_operation_error;
pub mod agent_work_authority;
pub mod agent_settings_validation;
pub mod agent_skill_status;
pub mod agent_creation_title;
pub mod agent_preference_record;
pub mod backup_retention;
pub mod budget_error;
pub mod capabilities;
pub mod capacity_recovery;
pub mod command_claim_request;
pub mod command_failure_code;
pub mod command_ledger;
pub mod command_ledger_error;
pub mod command_parent;
pub mod command_work;
pub mod connection_scope;
mod credential_prerequisite_error;
mod error;
mod execution_phase;
pub mod first_message_shape;
pub mod home_backup;
pub mod key_expiry;
pub mod lease;
pub mod mounted_file_runtime;
pub mod pause;
pub mod placement;
pub mod queued_message;
pub mod readiness;
pub mod retirement_expiry_evidence;
pub mod status;

pub use credential_prerequisite_error::SandboxCredentialPrerequisiteError;
pub use error::SandboxModelError;
pub use execution_phase::OpExecPhase;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
