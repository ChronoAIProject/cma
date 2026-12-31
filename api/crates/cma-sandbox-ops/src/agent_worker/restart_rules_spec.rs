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

pub open spec fn restart_parents_rule(active: bool, operation_in_flight: bool, workspace_ready: bool, worktree_ready: bool, result: bool) -> bool {
    result == ((active, operation_in_flight, workspace_ready, worktree_ready) == (true, false, true, true))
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

}
