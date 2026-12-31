verus! {

pub open spec fn retained_read_guard_rule(
    is_sandbox: bool, same_kind: bool, phase: OpExecPhase, guard: RetainedReadGuard,
) -> bool {
    match guard {
        RetainedReadGuard::Refused => !(is_sandbox && same_kind),
        RetainedReadGuard::BeforeDeadline => is_sandbox && same_kind && phase is Executing,
        RetainedReadGuard::PhaseOnly => is_sandbox && same_kind && phase is FencingRollback,
    }
}

pub open spec fn revive_generation_pinned_rule(high_water: u64, admitted: u64, pinned: bool) -> bool {
    pinned == (high_water == admitted)
}

pub open spec fn reopen_deletions_rule<T>(
    dispatched: Option<T>, deletions: ReopenDeletions<T>,
) -> bool {
    match deletions {
        ReopenDeletions::Dispatched(batch) => dispatched == Some(batch),
        ReopenDeletions::Pending => dispatched is None,
    }
}

pub open spec fn revive_slot_ready_rule(
    status: WorktreeStatus, worktree_agent: Option<&str>, agent: &str, ready: bool,
) -> bool {
    ready == (status is Ready && (worktree_agent matches Some(owner) && owner@ == agent@))
}

}
