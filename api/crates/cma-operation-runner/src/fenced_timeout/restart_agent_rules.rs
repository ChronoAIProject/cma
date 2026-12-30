#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_agent_rules_spec.rs");

/// The Restart timer that expires first; ties belong to the absolute cutoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartTimer {
    ExecutionCutoff { remaining_ms: u64 },
    OpenTimeout,
}

/// Rule — Only an Open timeout strictly shorter than the remaining cutoff wins.
#[cfg_attr(verus_keep_ghost, verus_spec(timer => ensures restart_timer_result(remaining_ms, open_timeout_ns, timer)))]
pub fn restart_timer(remaining_ms: u64, open_timeout_ns: u128) -> RestartTimer {
    let cutoff_ns = u128::from(remaining_ms) * 1_000_000;
    if cutoff_ns <= open_timeout_ns {
        RestartTimer::ExecutionCutoff { remaining_ms }
    } else {
        RestartTimer::OpenTimeout
    }
}

/// Why an existing lifecycle custody watch ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodyLoss {
    Withdrawn,
    Expired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartCustodyAction {
    Rollback,
    StaleFence,
    Retry,
}

/// Rule — At or after the cutoff, a lost watch routes to guarded rollback. Before it, withdrawal and expiry have distinct outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures restart_custody_result(loss, now_ms, cutoff_ms, action)))]
pub fn restart_custody(loss: CustodyLoss, now_ms: i64, cutoff_ms: i64) -> RestartCustodyAction {
    if now_ms >= cutoff_ms {
        return RestartCustodyAction::Rollback;
    }
    match loss {
        CustodyLoss::Withdrawn => RestartCustodyAction::StaleFence,
        CustodyLoss::Expired => RestartCustodyAction::Retry,
    }
}

/// The directly observed provider failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartProviderError<E> {
    StaleFence,
    AccessRevoked,
    Other(E),
}

/// How the resolved Restart effect enters the next operation step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartProviderNext<T, E> {
    Continue(T),
    StaleFence,
    Superseded,
    Failure(E),
}

/// The exact provider error and its disposition at the sampled cutoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RestartFailure<E> {
    pub error: E,
    pub reached_cutoff: bool,
}

/// Rule — A checked Restart result continues; stale custody and revoked access take their own refusal routes; only another failure needs a clock sample.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures restart_provider_reply_result(result, next)))]
pub fn restart_provider_reply<T, E>(
    result: Result<T, RestartProviderError<E>>,
) -> RestartProviderNext<T, E> {
    match result {
        Ok(reply) => RestartProviderNext::Continue(reply),
        Err(RestartProviderError::StaleFence) => RestartProviderNext::StaleFence,
        Err(RestartProviderError::AccessRevoked) => RestartProviderNext::Superseded,
        Err(RestartProviderError::Other(error)) => RestartProviderNext::Failure(error),
    }
}

/// Rule — A clock failure takes precedence. With a sample, preserve the exact provider failure and select cutoff recovery at equality or later.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures restart_provider_failure_result(error, cutoff_ms, observed, next)))]
pub fn restart_provider_failure<E, C>(
    error: E,
    cutoff_ms: i64,
    observed: Result<i64, C>,
) -> Result<RestartFailure<E>, C> {
    let now_ms = observed?;
    Ok(RestartFailure {
        error,
        reached_cutoff: now_ms >= cutoff_ms,
    })
}
