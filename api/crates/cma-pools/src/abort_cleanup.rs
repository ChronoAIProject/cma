//! Decide whether an aborted pool claim can wake its cleanup worker.

pub enum AbortCleanupAction<E> {
    WakeOutbox,
    Deferred(E),
}

pub fn abort_cleanup_action<T, E>(outcome: Result<T, E>) -> AbortCleanupAction<E> {
    match outcome {
        Ok(_) => AbortCleanupAction::WakeOutbox,
        Err(error) => AbortCleanupAction::Deferred(error),
    }
}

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
