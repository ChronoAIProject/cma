//! Runtime decisions owned by the Agent Manager composition boundary.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod health;
mod inventory;
mod restart;

pub use health::{dependency_failure, readiness_failure, MAX_CHECK_AGE_SECONDS};
pub use inventory::inventory_route;
pub use restart::{next_backoff, restart_delay, RESTART_WINDOW_SECONDS};

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
