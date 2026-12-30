#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delete_agent_rules_spec.rs");

/// The provider refusal observed while purging the original Delete target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeletePurgeFailure<E> {
    StaleFence,
    AccessRevoked,
    Retryable(E),
}

/// The worker action selected from the timed purge result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeletePurgeAction<R, E> {
    Settle(R),
    StaleFence,
    Superseded,
    Retry(E),
    AwaitingQuiescence,
}

/// Rule — A completed purge carries its exact receipt to guarded settlement. Timeout awaits quiescence; a provider error preserves its specific refusal or retry payload.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures delete_purge_action_result(reply, action)))]
pub fn delete_purge_action<R, E>(
    reply: Result<Option<R>, DeletePurgeFailure<E>>,
) -> DeletePurgeAction<R, E> {
    match reply {
        Ok(Some(receipt)) => DeletePurgeAction::Settle(receipt),
        Ok(None) => DeletePurgeAction::AwaitingQuiescence,
        Err(DeletePurgeFailure::StaleFence) => DeletePurgeAction::StaleFence,
        Err(DeletePurgeFailure::AccessRevoked) => DeletePurgeAction::Superseded,
        Err(DeletePurgeFailure::Retryable(error)) => DeletePurgeAction::Retry(error),
    }
}
