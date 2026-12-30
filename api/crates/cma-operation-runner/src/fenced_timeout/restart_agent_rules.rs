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

/// The observed result of the guarded Ready write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartReadyWrite {
    Applied,
    StaleFence,
    Superseded,
}

/// The original uncommitted disposition to carry through attachment release.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartUnpublished<E> {
    StaleFence,
    Superseded,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartReadyAction<E> {
    Activate,
    Release(RestartUnpublished<E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartActivationAction {
    RecordChoices,
    Recover,
}

/// Rule — Restart advances a previously recorded conversation generation exactly once and refuses missing or exhausted generations.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures restart_generation_result(recorded, next)))]
pub fn restart_generation(recorded: Option<u64>) -> Option<u64> {
    recorded?.checked_add(1)
}

/// Rule — A confirmed Ready write allows activation; every other result releases the same staging and carries the exact refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures restart_ready_action_result(observed, next)))]
pub fn restart_ready_action<E>(observed: Result<RestartReadyWrite, E>) -> RestartReadyAction<E> {
    match observed {
        Ok(RestartReadyWrite::Applied) => RestartReadyAction::Activate,
        Ok(RestartReadyWrite::StaleFence) => {
            RestartReadyAction::Release(RestartUnpublished::StaleFence)
        }
        Ok(RestartReadyWrite::Superseded) => {
            RestartReadyAction::Release(RestartUnpublished::Superseded)
        }
        Err(error) => RestartReadyAction::Release(RestartUnpublished::Failed(error)),
    }
}

/// Rule — Successful activation records choices; failed activation recovers the already published attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures restart_activation_result(activated, action)))]
pub fn restart_activation<E>(activated: Result<(), E>) -> RestartActivationAction {
    if activated.is_ok() {
        RestartActivationAction::RecordChoices
    } else {
        RestartActivationAction::Recover
    }
}

/// Borrowed identity of the retained Sandbox runtime behind the Restart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RestartRuntime<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

/// Rule — Restart needs one qualified ready process at the exact retained Sandbox, generation, Home and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures restart_runtime_matches_result(retained, observed, matches)))]
pub fn restart_runtime_matches(
    retained: RestartRuntime<'_>,
    observed: Option<RestartRuntime<'_>>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    retained.sandbox == observed.sandbox
        && retained.generation == observed.generation
        && retained.home == observed.home
        && retained.boot == observed.boot
}
