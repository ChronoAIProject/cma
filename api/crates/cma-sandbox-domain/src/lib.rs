//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod access_audit;
pub mod account_deletion;
pub mod admission;
pub mod agent_access;
pub mod agent_creation_title;
pub mod agent_preference_record;
pub mod backup_retention;
pub mod capacity_recovery;
pub mod command_ledger;
pub mod command_parent;
pub mod connection_scope;
mod error;
mod execution_phase;
pub mod home_backup;
pub mod home_recovery;
pub mod key_expiry;
pub mod lease;
pub mod pause;
pub mod placement;
pub mod profile_roster;
pub mod readiness;
pub mod retirement_expiry_evidence;
pub mod runtime_binding;
pub mod sandbox_operation;
pub mod status;

pub use error::SandboxModelError;
pub use execution_phase::OpExecPhase;
