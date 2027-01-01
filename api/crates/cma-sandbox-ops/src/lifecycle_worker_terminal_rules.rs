//! Retain the exact worker failure witness before cleanup, retry and receipt effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_worker_terminal_rules_spec.rs");

/// Rule — Only the original generic preparation failure can invoke the available retained-bootstrap cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_failed_bootstrap_rule(detail, expected, storage, result)))]
pub fn worker_failed_bootstrap<'a, S>(
    detail: Option<&str>,
    expected: &str,
    storage: Option<&'a S>,
) -> Option<&'a S> {
    match detail {
        Some(detail) if detail == expected => storage,
        _ => None,
    }
}

/// Rule — Requeue a quota refusal only for the original fresh Sandbox path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_quota_requeue_rule(fresh, quota, result)))]
pub fn worker_quota_requeue<Q>(fresh: bool, quota: Option<&Q>) -> bool {
    fresh && quota.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerFailureReceipt<Q> {
    Quota(Option<Q>),
    Ordinary,
}

/// Rule — The receipt code follows the actual quota refusal. Its exact payload is retained only with metadata enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_failure_receipt_rule(quota, metadata, result)))]
pub fn worker_failure_receipt<Q>(quota: Option<Q>, metadata: bool) -> WorkerFailureReceipt<Q> {
    match quota {
        Some(quota) if metadata => WorkerFailureReceipt::Quota(Some(quota)),
        Some(_) => WorkerFailureReceipt::Quota(None),
        None => WorkerFailureReceipt::Ordinary,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerFailureFence<F> {
    OperationOnly,
    ReadAvailability(F),
    Settle(F),
}

/// Rule — A quota outcome uses its original fence directly. Other fenced errors consult writer availability first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_failure_fence_rule(fence, quota, result)))]
pub fn worker_failure_fence<F>(fence: Option<F>, quota: bool) -> WorkerFailureFence<F> {
    match fence {
        None => WorkerFailureFence::OperationOnly,
        Some(original) if quota => WorkerFailureFence::Settle(original),
        Some(original) => WorkerFailureFence::ReadAvailability(original),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerOutcome<S, C, R, E> {
    Provisioned(S),
    Unavailable,
    Connection(C),
    Repository(R),
    Terminal(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerOutcomeRoute<S, C, R, E> {
    Succeed(S),
    Retry,
    WaitForConnection(C),
    WaitForRepository(R),
    SettleFailure(E),
}

/// Rule — Route the original work outcome without changing its receipt, required connection or failure evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_outcome_route_rule(observed, result)))]
pub fn worker_outcome_route<S, C, R, E>(observed: WorkerOutcome<S, C, R, E>) -> WorkerOutcomeRoute<S, C, R, E> {
    match observed {
        WorkerOutcome::Provisioned(agent) => WorkerOutcomeRoute::Succeed(agent),
        WorkerOutcome::Unavailable => WorkerOutcomeRoute::Retry,
        WorkerOutcome::Connection(connection) => WorkerOutcomeRoute::WaitForConnection(connection),
        WorkerOutcome::Repository(repository) => WorkerOutcomeRoute::WaitForRepository(repository),
        WorkerOutcome::Terminal(failure) => WorkerOutcomeRoute::SettleFailure(failure),
    }
}
