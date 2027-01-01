verus! {

pub open spec fn agent_restart_fence_rule(lease: LeaseObservation<'_>, result: Option<(u64, u64)>) -> bool {
    let qualified = lease.kind == MajorOpKind::RestartAgent && lease.phase == OpExecPhase::Executing
        && 1 <= lease.origin <= lease.fence;
    (result.is_some() <==> qualified)
        && (result.is_some() ==> result.unwrap() == (lease.origin, lease.fence))
}

pub open spec fn restart_cutoff_rule(deadline_ms: i64, headroom_ms: i64, result: i64) -> bool {
    let requested = deadline_ms as int - headroom_ms as int;
    if requested < i64::MIN as int {
        result == i64::MIN
    } else if requested > i64::MAX as int {
        result == i64::MAX
    } else {
        result as int + headroom_ms as int == deadline_ms as int
    }
}

pub open spec fn restart_remaining_rule(cutoff_ms: i64, now_ms: i64, result: u64) -> bool {
    let duration = cutoff_ms as int - now_ms as int;
    (result == 0) == (duration <= 0)
        && (duration > i64::MAX as int ==> result == i64::MAX as u64)
        && (0 < duration <= i64::MAX as int ==> now_ms as int + result as int == cutoff_ms as int)
}

pub open spec fn restart_parents_rule(
    sandbox: SandboxStatus,
    operation_in_flight: bool,
    workspace: WorkspaceStatus,
    worktree: WorktreeStatus,
    result: bool,
) -> bool {
    result == ((sandbox, operation_in_flight, workspace, worktree)
        == (SandboxStatus::Active, false, WorkspaceStatus::Ready, WorktreeStatus::Ready))
}

pub open spec fn restart_rollback_target_rule(target: RestartRollbackTarget<'_>, binding: Option<(Option<&str>, Option<u64>)>, worktree_revision: u64, home: Option<&str>, result: bool) -> bool {
    result == (binding.is_some() && binding.unwrap().0.is_some() && home.is_some()
        && (binding.unwrap().0.unwrap()@, binding.unwrap().1, worktree_revision, home.unwrap()@)
            == (target.boot@, Some(target.generation), target.worktree_revision, target.home@))
}

pub open spec fn restart_stop_fence_rule(current: u64, result: Option<u64>) -> bool {
    match result {
        Some(fence) => fence as int == current as int + 1,
        None => current == u64::MAX,
    }
}

pub open spec fn restart_reservation_retry_rule(
    cause: cma_operation_runner::fenced_timeout::RollbackCause,
    superseded: bool,
    deadline_ms: i64,
    headroom_ms: i64,
    store_now_ms: Option<i64>,
    result: RestartReservationRetry,
) -> bool {
    let candidate = deadline_ms as int - headroom_ms as int;
    let cutoff = if candidate < i64::MIN as int { i64::MIN as int }
        else if candidate > i64::MAX as int { i64::MAX as int } else { candidate };
    let delay = cutoff - store_now_ms.unwrap() as int;
    let retryable = superseded && cause is Deadline;
    if !retryable {
        result is Return
    } else if store_now_ms.is_none() {
        result is ReadStoreClock
    } else if 0 < delay <= 2000 {
        result matches RestartReservationRetry::Wait(ms) && ms as int == delay + 1
    } else {
        result is Return
    }
}

pub open spec fn restart_stop_window_rule(
    until_ms: i64, now_ms: i64, configured_ns: u128, result: RestartStopWindow,
) -> bool {
    let difference = until_ms as int - now_ms as int;
    let custody_ms = if difference > i64::MAX as int { i64::MAX as int } else { difference };
    if difference <= 0 {
        result is AwaitQuiescence
    } else if custody_ms * 1000000 <= configured_ns as int {
        result matches RestartStopWindow::Custody(ms) && ms as int == custody_ms
    } else {
        result is Configured
    }
}

pub open spec fn restart_rollback_reservation_rule<L>(
    observed: cma_operation_runner::fenced_timeout::Confirmed<Option<L>>,
    result: Result<Option<L>, cma_operation_runner::fenced_timeout::Outcome>,
) -> bool {
    use cma_operation_runner::fenced_timeout::{Confirmed, Outcome};
    match observed {
        Confirmed::Applied(lease) | Confirmed::Replayed(lease) => result == Ok(lease),
        Confirmed::StaleFence => result == Err(Outcome::StaleFence),
        Confirmed::Superseded => result == Err(Outcome::Superseded),
    }
}

pub open spec fn restart_rollback_stop_result_rule<Receipt, Error>(
    observed: Option<Result<Receipt, Option<Error>>>,
    result: RestartRollbackStop<Receipt, Error>,
) -> bool {
    &&& (result is StaleFence) <==> (observed == Some(Err(None)))
    &&& (result matches RestartRollbackStop::Validate(receipt)
        ==> observed == Some(Ok(receipt)))
    &&& (result matches RestartRollbackStop::Pending(error)
        ==> match error {
            None => observed.is_none(),
            Some(error) => observed == Some(Err(Some(error))),
        })
}

}
