use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeletePurgeFailure, restart_agent_rules::RestartProviderError,
    stop_agent_rules::StopReply,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_effect_rules_spec.rs");

/// Rule — A timed Stop keeps the original reply or retry error, distinguishes the
/// two authority refusals, and does not treat an elapsed timeout as acceptance.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures timed_stop_reply_rule(observed, reply)))]
pub fn timed_stop_reply<R, E>(
    observed: Option<Result<R, RestartProviderError<E>>>,
) -> StopReply<R, E> {
    match observed {
        Some(Ok(receipt)) => StopReply::Accepted(receipt),
        Some(Err(RestartProviderError::StaleFence)) => StopReply::StaleFence,
        Some(Err(RestartProviderError::AccessRevoked)) => StopReply::AccessRevoked,
        Some(Err(RestartProviderError::Other(error))) => StopReply::Failed(error),
        None => StopReply::TimedOut,
    }
}

/// Rule — A timed purge carries its original receipt, with no receipt after
/// timeout, and preserves both authority refusals and every retry error.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures timed_delete_reply_rule(observed, reply)))]
pub fn timed_delete_reply<R, E>(
    observed: Option<Result<R, RestartProviderError<E>>>,
) -> Result<Option<R>, DeletePurgeFailure<E>> {
    match observed {
        Some(Ok(receipt)) => Ok(Some(receipt)),
        Some(Err(RestartProviderError::StaleFence)) => Err(DeletePurgeFailure::StaleFence),
        Some(Err(RestartProviderError::AccessRevoked)) => Err(DeletePurgeFailure::AccessRevoked),
        Some(Err(RestartProviderError::Other(error))) => Err(DeletePurgeFailure::Retryable(error)),
        None => Ok(None),
    }
}
