verus! {

pub open spec fn worker_failed_bootstrap_rule<S>(
    detail: Option<&str>, expected: &str, storage: Option<&S>, result: Option<&S>,
) -> bool {
    if detail.is_some() && detail.unwrap()@ == expected@ {
        result == storage
    } else {
        result.is_none()
    }
}

pub open spec fn worker_quota_requeue_rule<Q>(fresh: bool, quota: Option<&Q>, result: bool) -> bool {
    result <==> (fresh && quota.is_some())
}

pub open spec fn worker_failure_receipt_rule<Q>(
    quota: Option<Q>, metadata: bool, result: WorkerFailureReceipt<Q>,
) -> bool {
    match result {
        WorkerFailureReceipt::Ordinary => quota.is_none(),
        WorkerFailureReceipt::Quota(None) => quota.is_some() && !metadata,
        WorkerFailureReceipt::Quota(Some(payload)) => metadata && quota == Some(payload),
    }
}

pub open spec fn worker_failure_fence_rule<F>(fence: Option<F>, quota: bool, result: WorkerFailureFence<F>) -> bool {
    match result {
        WorkerFailureFence::OperationOnly => fence.is_none(),
        WorkerFailureFence::ReadAvailability(original) => !quota && fence == Some(original),
        WorkerFailureFence::Settle(original) => quota && fence == Some(original),
    }
}

pub open spec fn worker_outcome_route_rule<S, C, R, E>(
    observed: WorkerOutcome<S, C, R, E>, result: WorkerOutcomeRoute<S, C, R, E>,
) -> bool {
    match result {
        WorkerOutcomeRoute::Succeed(agent) => observed == WorkerOutcome::Provisioned(agent),
        WorkerOutcomeRoute::Retry => observed is Unavailable,
        WorkerOutcomeRoute::WaitForConnection(connection) => observed == WorkerOutcome::Connection(connection),
        WorkerOutcomeRoute::WaitForRepository(repository) => observed == WorkerOutcome::Repository(repository),
        WorkerOutcomeRoute::SettleFailure(failure) => observed == WorkerOutcome::Terminal(failure),
    }
}

}
