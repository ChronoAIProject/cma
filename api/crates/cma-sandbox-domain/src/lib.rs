//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod admission;
pub mod backup_retention;
pub mod command_ledger;
pub mod command_parent;
mod error;
mod execution_phase;
pub mod home_backup;
pub mod lease;
pub mod placement;
pub mod readiness;
pub mod status;

pub use error::SandboxModelError;
pub use execution_phase::OpExecPhase;
