//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod access_audit;
mod access_services;
pub mod account_deletion;
pub mod admission;
pub mod agent;
pub mod agent_access;
pub mod agent_access_records;
pub mod agent_access_tool_records;
pub mod agent_connection_rules;
pub mod agent_log_records;
pub mod agent_observation_records;
pub mod agent_operation;
pub mod agent_operation_delivery;
pub mod agent_preference_record;
pub mod agent_read_records;
mod agent_recovery_validation;
pub mod agent_runtime_metadata;
pub mod agent_setting_record;
pub mod agent_skill_records;
pub mod agent_skill_status;
pub mod agent_startup_ready;
pub mod agent_work;
pub mod background_checkpoint_records;
pub mod backup_retention;
pub mod binding;
pub mod budget_error;
pub mod capabilities;
pub mod capacity_recovery;
pub mod checkpoint;
pub mod checkpoint_capture_records;
pub mod command_ledger;
pub mod command_parent;
pub mod connection_scope;
pub mod credential;
mod credential_prerequisite_error;
pub mod credential_records;
mod error;
pub mod execution;
mod execution_phase;
pub mod failed_provision_record;
pub mod first_message;
pub mod first_message_shape;
pub mod home;
pub mod home_backup;
pub mod home_custody;
pub mod home_native;
pub mod home_recovery_records;
pub mod home_restore_custody;
pub mod home_restore_records;
pub mod inline_workspace;
pub mod interruption;
pub mod lease;
pub mod lifecycle;
pub mod lifecycle_blocker;
pub mod lifecycle_metadata;
pub mod live_fragment_records;
pub mod original_open_receipt;
mod owner_agent_restart;
mod owner_agent_stop;
pub mod ownership;
pub mod pause;
pub mod placement;
pub mod profiles;
pub mod provenance_records;
pub mod provision;
pub mod queued_message;
pub mod quota;
pub mod quota_usage;
pub mod readiness;
pub mod recovery_generation;
pub mod released_lane;
mod repository_credential_requirement;
pub mod retained_launch_protocol;
pub mod retained_operation_recovery;
pub mod retained_runtime_migration;
pub mod retained_runtime_records;
pub mod retirement_archive_record;
mod retirement_credential;
pub mod rotation_records;
pub mod runtime_binding;
pub mod runtime_reservation;
pub mod runtime_update_records;
pub mod sandbox_origin;
pub mod share_change;
pub mod status;
pub mod store;
pub mod task_acceptance_records;
pub mod trigger_first_message_binding;
pub mod turn_timeout;
pub mod typed_failure;
pub mod unpublished_recovery_records;
pub mod work_retry;
pub mod workspace;
pub mod workspace_commit;
pub mod workspace_effect;
pub mod workspace_prepare_observations;
pub mod workspace_prepare_recovery;
pub mod workspace_work;
pub mod worktree;
pub mod worktree_recovery_records;

pub use access_services::validate_access_services;
pub use agent_recovery_validation::{
    is_indeterminate_checkout, is_numbered_checkout_failure, recovery_startup_id, valid_operation,
};
pub use credential_prerequisite_error::SandboxCredentialPrerequisiteError;
pub use error::SandboxModelError;
pub use execution_phase::OpExecPhase;
pub use repository_credential_requirement::RepositoryCredentialRequirement;

/// Schema version carried by retained Agent interaction commands and events.
pub const AGENT_IO_SCHEMA_VERSION: u16 = 1;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
