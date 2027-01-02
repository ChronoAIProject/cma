use cma_operation_runner::fenced_timeout::create_workspace_guarded_publication::*;
use cma_sandbox_domain::{lease::{ActiveOpLease, lease_facts}, runtime_binding::{RuntimeBinding,exact_runtime_binding_fields}, status::{SandboxStatus, WorkspaceStatus}};
use vstd::prelude::*;

verus! {

pub fn check_workspace_locked_publication_parent(before: &RuntimeBinding, after: &RuntimeBinding) {
    let parent = WorkspacePublicationParent { owner: "owner", status: SandboxStatus::Active, credential_generation: 7, runtime: Some(before), runtime_high_water: 9, capturing: false, archive_pending: false };
    let other = WorkspacePublicationParent { runtime: Some(after), ..parent };
    let exact = workspace_locked_publication_parent_matches(parent, parent, 7u64, 7, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let home_changed = workspace_locked_publication_parent_matches(parent, parent, 7u64, 8, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let capture = workspace_locked_publication_parent_matches(parent, WorkspacePublicationParent { capturing: true, ..parent }, 7u64, 7, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let archive = workspace_locked_publication_parent_matches(parent, WorkspacePublicationParent { archive_pending: true, ..parent }, 7u64, 7, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let runtime = workspace_locked_publication_parent_matches(parent, other, 7u64, 7, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let wrong_owner = workspace_locked_publication_parent_matches(parent, WorkspacePublicationParent { owner: "other", ..parent }, 7u64, 7, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let wrong_status = workspace_locked_publication_parent_matches(parent, WorkspacePublicationParent { status: SandboxStatus::Paused, ..parent }, 7u64, 7, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let wrong_key = workspace_locked_publication_parent_matches(parent, WorkspacePublicationParent { credential_generation: 8, ..parent }, 7u64, 7, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let wrong_high_water = workspace_locked_publication_parent_matches(parent, WorkspacePublicationParent { runtime_high_water: 10, ..parent }, 7u64, 7, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let ghost b = match &before.boot_id { Some(boot) => Some(boot@), None => None };
    let ghost a = match &after.boot_id { Some(boot) => Some(boot@), None => None };
    assert(exact); // checks workspace_locked_publication_parent_result with create_workspace_guarded_publication_client::check_workspace_locked_publication_parent in create_workspace_guarded_publication::locked_parent_checks_every_authority_coordinate
    assert(!home_changed);
    assert(!capture);
    assert(!archive);
    assert(!wrong_owner);
    assert(!wrong_status);
    assert(!wrong_key);
    assert(!wrong_high_water);
    assert(runtime <==> exact_runtime_binding_fields(before) == exact_runtime_binding_fields(after));
    assert(exact_runtime_binding_fields(before) == (b, before.runtime_id@, before.runtime_version@, before.provision_generation, before.bound_at@));
    assert(exact_runtime_binding_fields(after) == (a, after.runtime_id@, after.runtime_version@, after.provision_generation, after.bound_at@));
}

pub fn check_workspace_rollback_fence(lease: &ActiveOpLease, removal: &ActiveOpLease, rollback: &ActiveOpLease)
    requires lease_facts(lease).1 is CreateWorkspace, lease_facts(lease).7 is Executing,
        lease_facts(removal).1 is RemoveWorkspace, lease_facts(removal).7 is Executing,
        lease_facts(rollback).1 is CreateWorkspace, lease_facts(rollback).7 is FencingRollback,
{
    let allowed = workspace_rollback_fence(WorkspaceStatus::Preparing, lease);
    let wrong_status = workspace_rollback_fence(WorkspaceStatus::Removing, lease);
    let removing = workspace_rollback_fence(WorkspaceStatus::Removing, removal);
    let fenced = workspace_rollback_fence(WorkspaceStatus::Preparing, rollback);
    let ghost facts = lease_facts(lease);
    assert((allowed matches Some(plan) && (plan.status@, plan.kind@, plan.phase@, plan.rollback_phase@, plan.deadline_comparison@) == ("preparing"@, "create_workspace"@, "executing"@, "fencing_rollback"@, "$lte"@) && (plan.operation@, plan.member@, plan.fence, plan.deadline_at_ms) == (facts.0, facts.4, facts.2, facts.6)) && wrong_status is None && (removing matches Some(plan) && (plan.status@, plan.kind@, plan.deadline_comparison@) == ("removing"@,"remove_workspace"@,"$lte"@)) && fenced is None); // checks workspace_rollback_fence_result with create_workspace_guarded_publication_client::check_workspace_rollback_fence in create_workspace_guarded_publication::workspace_rollback_guard_includes_exact_server_equality_and_lease
}

pub fn check_workspace_rollback_write() {
    let one = workspace_rollback_write(1);
    let zero = workspace_rollback_write(0);
    let many = workspace_rollback_write(2);
    assert(one is Applied && zero is InspectMiss && many is InspectMiss); // checks workspace_rollback_write_result with create_workspace_guarded_publication_client::check_workspace_rollback_write in create_workspace_guarded_publication::rollback_write_requires_one_match
}

pub fn check_workspace_fence_miss() {
    let stale = workspace_fence_miss(WorkspaceFenceObservation::Stale);
    let current = workspace_fence_miss(WorkspaceFenceObservation::Current);
    let superseded = workspace_fence_miss(WorkspaceFenceObservation::Superseded);
    assert(stale is Stale && current is Superseded && superseded is Superseded); // checks workspace_fence_miss_result with create_workspace_guarded_publication_client::check_workspace_fence_miss in create_workspace_guarded_publication::rollback_miss_preserves_stale_and_superseded_distinction
}

proof fn workspace_locked_publication_parent_matches_has_one_answer<H, F: FnOnce(H, H) -> bool>(
    expected: WorkspacePublicationParent<'_>, observed: WorkspacePublicationParent<'_>,
    expected_home: H, observed_home: H, same_home: F, first: bool, second: bool,
)
    requires
        workspace_home_comparison_bound(expected, observed, expected_home, observed_home, same_home),
        workspace_locked_publication_parent_result(expected, observed, expected_home, observed_home, same_home, first),
        workspace_locked_publication_parent_result(expected, observed, expected_home, observed_home, same_home, second),
    ensures first == second,
{}

}
