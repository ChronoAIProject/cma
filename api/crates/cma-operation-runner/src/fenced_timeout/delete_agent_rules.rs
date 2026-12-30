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

/// Rule — A runtime hold floors the configured delay at 30 seconds. Without a hold, only Stop caps it at one second. No override keeps the exact configured duration.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures control_retry_delay_result(is_hold, is_stop, configured_ns, next)))]
pub fn control_retry_delay(is_hold: bool, is_stop: bool, configured_ns: u128) -> Option<u64> {
    if is_hold && configured_ns < 30_000_000_000 {
        Some(30)
    } else if !is_hold && is_stop && configured_ns > 1_000_000_000 {
        Some(1)
    } else {
        None
    }
}

/// Rule — The guarded retry uses the original base delay until the policy parks the work.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures control_retry_write_delay_result(base, policy, parked, delay)))]
pub fn control_retry_write_delay<D>(base: D, policy: D, parked: bool) -> D {
    if parked {
        policy
    } else {
        base
    }
}
