//! Admission-side preparation and execution of retained Agent commands.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod execution;
pub mod media_continuations;
mod preparation;
pub mod readiness;
mod reconcile_schedule;
mod trigger_execution;

pub use execution::ResourceCommandExecution;
pub use reconcile_schedule::{ReconcileSchedule, MAX_DEFERRED, RECONCILE_AUDIT_INTERVAL};
