//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod admission;
pub mod command_ledger;
pub mod command_parent;
mod error;
pub mod placement;
pub mod readiness;
pub mod status;

pub use error::SandboxModelError;
