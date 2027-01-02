//! Decide whether an aborted pool claim can wake its cleanup worker.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("abort_cleanup_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AbortCleanupAction<E> {
    WakeOutbox,
    Deferred(E),
}

/// Wake after an acknowledged activation. Preserve the original failure for deferred recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures abort_cleanup_action_rule(outcome, result)))]
pub fn abort_cleanup_action<T, E>(outcome: Result<T, E>) -> AbortCleanupAction<E> {
    match outcome {
        Ok(_) => AbortCleanupAction::WakeOutbox,
        Err(error) => AbortCleanupAction::Deferred(error),
    }
}

// formal: core — Notify the outbox or record the checked activation failure. | abort_cleanup::abort_cleanup_action
pub fn activate_abort_cleanup<T, E>(
    outcome: Result<T, E>,
    wake_outbox: impl FnOnce(),
    record_deferred: impl FnOnce(E),
) {
    match abort_cleanup_action(outcome) {
        AbortCleanupAction::WakeOutbox => wake_outbox(),
        AbortCleanupAction::Deferred(error) => record_deferred(error),
    }
}
