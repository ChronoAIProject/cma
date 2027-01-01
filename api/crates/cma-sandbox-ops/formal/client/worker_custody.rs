use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use cma_sandbox_ops::agent_worker::restart_rules::*;
use cma_sandbox_ops::workspace_worker::authority_rules::*;

verus! {

pub fn check_workspace_effect_deadline_rule(executing: bool, deadline: i64) {
    let result = workspace_effect_deadline(executing, deadline);
    assert(result.is_some() ==> executing && result.unwrap() as int == deadline as int); // checks workspace_effect_deadline_rule with check_workspace_effect_deadline_rule in worker_custody::workspace_effect_deadline_rule
    let ready = workspace_effect_deadline(true, 10);
    assert(ready == Some(10));
    let refused = workspace_effect_deadline(false, 10);
    assert(refused.is_none());
}

pub fn check_workspace_claimed_fence_rule(lease: Option<(&str, u64)>, holder: &str) {
    let fence = workspace_claimed_fence(lease, holder);
    assert(fence.is_some() ==> lease.is_some() && lease.unwrap().0@ == holder@ && fence == Some(lease.unwrap().1)); // checks workspace_claimed_fence_rule with check_workspace_claimed_fence_rule in worker_custody::workspace_claimed_fence_rule
    let exact = workspace_claimed_fence(Some(("worker", 7)), "worker");
    assert(exact == Some(7));
    let foreign = workspace_claimed_fence(Some(("other", 7)), "worker");
    assert(foreign.is_none());
}

pub fn check_workspace_parent_rule(parent: WorkspaceParent<'_>, sandbox: &str, owner: &str) {
    let ghost expected = parent.owner;
    let result = workspace_parent_allows(parent, sandbox, owner);
    assert(result ==> owner@ == expected@); // checks workspace_parent_rule with check_workspace_parent_rule in worker_custody::workspace_parent_rule
    let parent = WorkspaceParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active, profile_bootstrap_ready: false, credential_delivered: true, capturing_checkpoint: false, archive_verified: None };
    let ready = workspace_parent_allows(parent, "sandbox", "owner");
    assert(ready);
    let parent = WorkspaceParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active, profile_bootstrap_ready: false, credential_delivered: true, capturing_checkpoint: false, archive_verified: None };
    let foreign = workspace_parent_allows(parent, "sandbox", "other");
    assert(!foreign);
}

pub fn check_workspace_mutation_plan_rule(
    parent: WorkspaceParent<'_>, sandbox: &str, owner: &str,
    runtime: Option<(Option<u64>, &str)>, high_water: u64,
    home: Option<WorkspaceHome<u64, u64>>, fence: u64,
) {
    let ghost original_id = parent.sandbox_id;
    let ghost original_home = home;
    let plan = workspace_mutation_plan(parent, sandbox, owner, runtime, high_water, home, fence);
    assert(match plan { WorkspaceMutationPlan::Authorized { .. } => original_home.is_some() && !original_home.unwrap().released, _ => true }); // checks workspace_mutation_plan_rule with check_workspace_mutation_plan_rule in worker_custody::workspace_provenance_binds_the_retained_parent
    if let WorkspaceMutationPlan::Authorized { originating_fence, sandbox_id, generation, boot_id, request, receipt } = plan {
        assert(originating_fence == fence && sandbox_id@ == original_id@);
        assert(runtime.unwrap().1@ == boot_id@ && generation == high_water);
        assert(original_home.unwrap().request == request && original_home.unwrap().receipt == Some(receipt));
    }
    let active = WorkspaceParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active,
        profile_bootstrap_ready: false, credential_delivered: true, capturing_checkpoint: false, archive_verified: None };
    let home = WorkspaceHome { request: 3_u64, receipt: Some(4_u64), released: true };
    let released = workspace_mutation_plan(active, "sandbox", "owner", Some((Some(7), "boot")), 7, Some(home), 9);
    assert(released is NotReady);
}

pub fn check_workspace_runtime_rule(high: u64, recorded: Option<u64>, boot: Option<&str>) {
    let result = workspace_runtime_identity(recorded, high, boot);
    assert(result.is_some() ==> recorded == Some(high) && result.unwrap().0 == high); // checks workspace_runtime_rule with check_workspace_runtime_rule in worker_custody::workspace_runtime_rule
    proof { reveal_strlit("boot"); }
    let exact = workspace_runtime_identity(Some(7), 7, Some("boot"));
    assert(exact == Some((7, "boot")));
    let old = workspace_runtime_identity(Some(6), 7, Some("boot"));
    assert(old.is_none());
}

pub fn check_agent_restart_fence_rule(
    kind: MajorOpKind, phase: OpExecPhase, origin: u64, current: u64,
) {
    let observation = LeaseObservation {
        id: "restart", kind, fence: current, owner: "worker", until_ms: 20, deadline_ms: 30, phase, origin,
    };
    let fences = restart_admitted_fences(observation);
    assert(fences.is_some() ==> kind == MajorOpKind::RestartAgent && phase == OpExecPhase::Executing && origin > 0 && origin <= current && fences.unwrap() == (origin, current)); // checks agent_restart_fence_rule with check_agent_restart_fence_rule in worker_custody::agent_restart_fence_rule
    assert(kind == MajorOpKind::RestartAgent && phase == OpExecPhase::Executing && 0 < origin <= current
        ==> fences == Some((origin, current)));

    let executing = LeaseObservation {
        id: "restart", kind: MajorOpKind::RestartAgent, fence: 7, owner: "worker",
        until_ms: 20, deadline_ms: 30, phase: OpExecPhase::Executing, origin: 5,
    };
    let equal = LeaseObservation { origin: 7, ..executing };
    let future = LeaseObservation { origin: 8, ..executing };
    let missing = LeaseObservation { origin: 0, ..executing };
    let stopped = LeaseObservation { phase: OpExecPhase::FencingRollback, ..executing };
    let foreign = LeaseObservation { kind: MajorOpKind::StopAgent, ..executing };
    let handoff = restart_admitted_fences(executing);
    let equal = restart_admitted_fences(equal);
    let future = restart_admitted_fences(future);
    let missing = restart_admitted_fences(missing);
    let stopped = restart_admitted_fences(stopped);
    let foreign = restart_admitted_fences(foreign);
    assert(handoff == Some((5, 7)));
    assert(equal == Some((7, 7)));
    assert(future.is_none());
    assert(missing.is_none());
    assert(stopped.is_none());
    assert(foreign.is_none());
}

pub fn check_restart_cutoff_rule(deadline: i64, headroom: i64) {
    let cutoff = restart_cutoff_ms(deadline, headroom);
    assert(i64::MIN as int <= deadline as int - headroom as int <= i64::MAX as int ==> cutoff as int + headroom as int == deadline as int); // checks restart_cutoff_rule with check_restart_cutoff_rule in worker_custody::restart_cutoff_rule
    let budget = restart_cutoff_ms(45_000, 4_000);
    assert(budget == 41_000);
    let saturated = restart_cutoff_ms(i64::MIN, 4_000);
    assert(saturated == i64::MIN);
}

pub fn check_restart_remaining_rule(cutoff: i64, now: i64) {
    let duration = restart_remaining_ms(cutoff, now);
    assert((duration == 0) == (now >= cutoff)); // checks restart_remaining_rule with check_restart_remaining_rule in worker_custody::restart_remaining_rule
    let live = restart_remaining_ms(100, 75);
    assert(live == 25);
    let expired = restart_remaining_ms(100, 101);
    assert(expired == 0);
}

pub fn check_restart_parents_rule(
    sandbox: SandboxStatus, in_flight: bool, workspace: WorkspaceStatus, worktree: WorktreeStatus,
) {
    let allowed = restart_parents_ready(sandbox, in_flight, workspace, worktree);
    assert(allowed ==> sandbox is Active && !in_flight && workspace is Ready && worktree is Ready); // checks restart_parents_rule with check_restart_parents_rule in worker_custody::restart_parents_rule
    let available = restart_parents_ready(SandboxStatus::Active, false, WorkspaceStatus::Ready, WorktreeStatus::Ready);
    assert(available);
    let occupied = restart_parents_ready(SandboxStatus::Active, true, WorkspaceStatus::Ready, WorktreeStatus::Ready);
    assert(!occupied);
    let paused = restart_parents_ready(SandboxStatus::Paused, false, WorkspaceStatus::Ready, WorktreeStatus::Ready);
    assert(!paused);
}

pub fn check_restart_rollback_target_rule(target: RestartRollbackTarget<'_>, actual: u64) {
    let ghost expected = target.worktree_revision;
    let allowed = restart_rollback_target_matches(target, Some((Some("boot"), Some(8))), actual, Some("home"));
    assert(allowed ==> expected == actual); // checks restart_rollback_target_rule with check_restart_rollback_target_rule in worker_custody::restart_rollback_target_rule
    let target = RestartRollbackTarget { boot: "boot", generation: 8, worktree_revision: 4, home: "home" };
    let exact = restart_rollback_target_matches(target, Some((Some("boot"), Some(8))), 4, Some("home"));
    assert(exact);
    let target = RestartRollbackTarget { boot: "boot", generation: 8, worktree_revision: 4, home: "home" };
    let changed = restart_rollback_target_matches(target, Some((Some("other"), Some(8))), 4, Some("home"));
    assert(!changed);
}

pub fn check_restart_stop_fence_rule(original: u64) {
    let stop = restart_stop_fence(original);
    assert(stop.is_some() ==> stop.unwrap() as int == original as int + 1); // checks restart_stop_fence_rule with check_restart_stop_fence_rule in worker_custody::restart_stop_fence_rule
    let next = restart_stop_fence(6);
    assert(next == Some(7));
    let overflow = restart_stop_fence(u64::MAX);
    assert(overflow.is_none());
}

}
