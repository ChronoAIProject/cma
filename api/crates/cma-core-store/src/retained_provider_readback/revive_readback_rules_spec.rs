use super::rules::retained_comparison_single_answer;
use cma_sandbox_domain::lease::lease_renews_rule;

verus! {

pub open spec fn retained_read_guard_rule(
    resource: &OperationResource, observed: MajorOpKind, requested: MajorOpKind,
    phase: OpExecPhase, guard: RetainedReadGuard,
) -> bool {
    match guard {
        RetainedReadGuard::Refused => !(resource is Sandbox && observed as u8 == requested as u8),
        RetainedReadGuard::BeforeDeadline => resource is Sandbox && observed as u8 == requested as u8 && phase is Executing,
        RetainedReadGuard::PhaseOnly => resource is Sandbox && observed as u8 == requested as u8 && phase is FencingRollback,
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

pub open spec fn retained_target_rule(
    kind: MajorOpKind, target: &QuiescenceTarget, generation: u64, route: Option<RetainedTarget>,
) -> bool {
    match (kind, *target) {
        (MajorOpKind::ReviveSandbox, QuiescenceTarget::Allocation { allocation_id, claim, controller }) =>
            route matches Some(RetainedTarget::Revive(allocation))
                && allocation.allocation_id@ == allocation_id@
                && allocation.generation == generation
                && (match claim {
                    Some(version) => allocation.claim matches Some(kept)
                        && kept.uid@ == version.uid@
                        && kept.resource_version@ == version.resource_version@,
                    None => allocation.claim is None,
                })
                && (match controller {
                    Some(version) => allocation.controller_uid matches Some(uid) && uid@ == version.uid@,
                    None => allocation.controller_uid is None,
                }),
        (MajorOpKind::PauseSandbox, QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity }) =>
            route matches Some(RetainedTarget::Pause(runtime))
                && runtime.runtime_id@ == runtime_id@
                && runtime.boot_id@ == boot_id@
                && runtime.home_identity@ == home_identity@
                && runtime.generation == generation,
        _ => route is None,
    }
}

#[verifier::prophetic]
pub open spec fn stored_target_rule<T, F: FnOnce(T, T) -> bool>(
    stored: Option<T>, requested: T, same: F, matches: bool,
) -> bool {
    match stored {
        Some(recorded) => same.ensures((recorded, requested), matches),
        None => !matches,
    }
}

pub open spec fn retained_row_counters_current(
    counters: (StoredCounter, StoredCounter), expected: (u32, u64),
) -> bool {
    super::rules::retained_provider_counter_binding(counters.0, counters.1, expected.0, expected.1, true)
}

#[verifier::prophetic]
pub open spec fn retained_row_binding<T, F: FnOnce(T, T) -> bool>(
    counters: (StoredCounter, StoredCounter), expected: (u32, u64),
    stored: Option<T>, requested: T, same: F, accepted: bool,
) -> bool {
    let current = super::rules::retained_provider_counter_binding(
        counters.0, counters.1, expected.0, expected.1, true,
    );
    accepted <==> current && stored_target_rule(stored, requested, same, true)
}

pub open spec fn retained_custody_rule(
    current: Option<&ActiveOpLease>, admitted: &ActiveOpLease, custody: RetainedCustody,
) -> bool {
    match custody {
        RetainedCustody::Held(lease) => current == Some(lease) && lease_renews_rule(admitted, lease, true),
        RetainedCustody::Missing => current is None,
        RetainedCustody::Superseded => current is Some && lease_renews_rule(admitted, current->0, false),
    }
}

pub open spec fn compared_lease_rule(
    expected: Option<&ActiveOpLease>, current: Option<&ActiveOpLease>, compared: Option<&ActiveOpLease>,
) -> bool {
    let renewed = expected is Some && current is Some && lease_renews_rule(expected->0, current->0, true);
    compared == (if renewed { current } else { expected })
}

}
