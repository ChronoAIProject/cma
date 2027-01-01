use cma_sandbox_ops::lifecycle_worker_terminal_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_worker_failed_bootstrap_rule() {
    let store = 41u64;
    let exact = worker_failed_bootstrap(Some("generic"), "generic", Some(&store));
    let foreign = worker_failed_bootstrap(Some("other"), "generic", Some(&store));
    let missing = worker_failed_bootstrap(None, "generic", Some(&store));
    let absent = worker_failed_bootstrap(Some("generic"), "generic", None::<&u64>);
    assert(exact.is_some() && *exact.unwrap() == 41u64 && foreign.is_none() && missing.is_none() && absent.is_none()); // checks worker_failed_bootstrap_rule with check_worker_failed_bootstrap_rule in lifecycle_readiness::worker_terminal_preserves_original_refusal_and_fenced_route
}

pub fn check_worker_quota_requeue_rule() {
    let result = 19u64;
    let fresh = worker_quota_requeue(true, Some(&result));
    let retained = worker_quota_requeue(false, Some(&result));
    let absent = worker_quota_requeue(true, None::<&u64>);
    assert(fresh && !retained && !absent); // checks worker_quota_requeue_rule with check_worker_quota_requeue_rule in lifecycle_readiness::worker_terminal_preserves_original_refusal_and_fenced_route
}

pub fn check_worker_failure_receipt_rule() {
    let enabled = worker_failure_receipt(Some(11u8), true);
    let disabled = worker_failure_receipt(Some(11u8), false);
    let ordinary = worker_failure_receipt(None::<u8>, true);
    assert(enabled == WorkerFailureReceipt::Quota(Some(11u8)) && disabled == WorkerFailureReceipt::Quota(None) && ordinary is Ordinary); // checks worker_failure_receipt_rule with check_worker_failure_receipt_rule in lifecycle_readiness::worker_terminal_preserves_original_refusal_and_fenced_route
}

pub fn check_worker_failure_fence_rule() {
    let absent = worker_failure_fence(None::<u64>, true);
    let ordinary = worker_failure_fence(Some(47u64), false);
    let quota = worker_failure_fence(Some(47u64), true);
    assert(absent is OperationOnly && ordinary == WorkerFailureFence::ReadAvailability(47u64) && quota == WorkerFailureFence::Settle(47u64)); // checks worker_failure_fence_rule with check_worker_failure_fence_rule in lifecycle_readiness::worker_terminal_preserves_original_refusal_and_fenced_route
}

pub fn check_worker_outcome_route_rule() {
    let success = worker_outcome_route::<u8, u16, u32, u64>(WorkerOutcome::Provisioned(1));
    let retry = worker_outcome_route::<u8, u16, u32, u64>(WorkerOutcome::Unavailable);
    let connection = worker_outcome_route::<u8, u16, u32, u64>(WorkerOutcome::Connection(2));
    let repository = worker_outcome_route::<u8, u16, u32, u64>(WorkerOutcome::Repository(3));
    let terminal = worker_outcome_route::<u8, u16, u32, u64>(WorkerOutcome::Terminal(4));
    let ghost same = success == WorkerOutcomeRoute::Succeed(1) && retry is Retry
        && connection == WorkerOutcomeRoute::WaitForConnection(2)
        && repository == WorkerOutcomeRoute::WaitForRepository(3)
        && terminal == WorkerOutcomeRoute::SettleFailure(4);
    assert(same); // checks worker_outcome_route_rule with check_worker_outcome_route_rule in lifecycle_readiness::worker_terminal_preserves_original_refusal_and_fenced_route
}

}
