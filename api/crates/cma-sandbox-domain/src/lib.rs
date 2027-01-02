//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod access_audit;
mod access_services;
pub mod account_deletion;
pub mod admission;
pub mod agent_access;
pub mod agent_creation_title;
pub mod agent_observations;
pub mod agent_preference_record;
pub mod agent_title;
pub mod agent_startup_ready;
pub mod agent_transition;
pub mod answer_context;
pub mod backup_retention;
pub mod background_checkpoint_validation;
pub mod capacity_recovery;
pub mod command_ledger;
pub mod command_parent;
pub mod connection_scope;
pub mod custom_runtime_authority;
pub mod credential_endpoint;
mod credential_prerequisite_error;
pub mod credential_reaches;
pub mod credential_scope;
mod error;
mod execution_phase;
pub mod first_message_shape;
pub mod home_backup;
pub mod home_recovery;
pub mod home_restore_custody;
pub mod key_expiry;
pub mod lease;
pub mod mutation_guard;
pub mod ownership;
pub mod owner_pause;
pub mod pause;
pub mod placement;
pub mod profile_roster;
pub mod readiness;
pub mod retirement_expiry_evidence;
pub mod retained_checkpoint_validation;
pub mod retained_home_validation;
pub mod runtime_binding;
pub mod sandbox_operation;
pub mod rotation_agent_roster;
pub mod sandbox_validation_order;
pub mod sandbox_credential_validation;
pub mod sandbox_lifecycle_validation;
pub mod sandbox_runtime_validation;
pub mod sandbox_service_validation;
pub mod sandbox_service_rosters;
pub mod sandbox_validation;
pub mod sandbox_service_validation;
pub mod sandbox_runtime_validation;
pub mod sandbox_lifecycle_order;
pub mod sandbox_lifecycle_validation;
pub mod sandbox_entry_validation;
pub mod sandbox_credential_state;
pub mod sandbox_credential_validation;
pub mod profiles;
mod repository_credential_requirement;
pub mod share_change;
pub mod status;
pub mod work_lease_authority;
pub mod validation_stage_order;
pub mod workspace_bootstrap;

pub use access_services::validate_access_services;
pub use credential_prerequisite_error::SandboxCredentialPrerequisiteError;
pub use error::SandboxModelError;
pub use execution_phase::OpExecPhase;
pub use repository_credential_requirement::RepositoryCredentialRequirement;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

pub mod bootstrap_inputs;

pub mod first_message_validation;
pub mod first_message_failure;
pub mod agent_preferences;
pub mod runtime_image;

pub mod custom_runtime_validation;
pub mod retained_checkpoint_callers;
pub mod retained_home_callers;
