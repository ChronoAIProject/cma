//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod access_audit;
pub mod account_deletion;
pub mod admission;
pub mod agent_access;
pub mod capacity_recovery;
mod error;
pub mod lease;
pub mod placement;
pub mod status;

pub use error::SandboxModelError;
