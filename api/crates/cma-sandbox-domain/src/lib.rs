//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod admission;
pub mod backup_retention;
mod error;
pub mod home_backup;
pub mod lease;
pub mod placement;
pub mod status;

pub use error::SandboxModelError;
