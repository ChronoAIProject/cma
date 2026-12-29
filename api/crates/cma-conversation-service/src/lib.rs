//! Admission-side preparation and execution of retained Agent commands.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod command_entry;
mod execution;
pub mod media_continuations;
mod preparation;
pub mod readiness;
mod reconcile_retry;
mod reconcile_schedule;
mod trigger_execution;

#[doc(hidden)]
pub use command_entry::{command_entry, CommandEntry};
pub use execution::ResourceCommandExecution;
pub use reconcile_retry::{retry_after_invalidation, RetryAfterInvalidation, MAX_DEFERRED};
pub use reconcile_schedule::{ReconcileSchedule, RECONCILE_AUDIT_INTERVAL};
