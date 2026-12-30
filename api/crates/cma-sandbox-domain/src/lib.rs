//! Pure lifecycle and placement rules for Agent Manager Sandboxes and their descendants.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod admission;
mod error;
mod execution_phase;
pub mod lease;
pub mod pause;
pub mod placement;
pub mod removal;
pub mod status;

pub use error::SandboxModelError;
pub use execution_phase::OpExecPhase;
