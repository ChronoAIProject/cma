use cma_operation_runner::fenced_timeout::create_workspace_guarded_publication::*;
use cma_sandbox_domain::{lease::{ActiveOpLease, lease_facts}, runtime_binding::RuntimeBinding, status::{SandboxStatus, WorkspaceStatus}};
use vstd::prelude::*;

verus! {

pub fn check_workspace_locked_publication_parent(before: &RuntimeBinding, after: &RuntimeBinding) {
    let parent = WorkspacePublicationParent { owner: "owner", status: SandboxStatus::Active, credential_generation: 7, runtime: Some(before), runtime_high_water: 9, capturing: false, archive_pending: false };
    let other = WorkspacePublicationParent { runtime: Some(after), ..parent };
    let exact = workspace_locked_publication_parent_matches(parent, parent, true);
    let home_changed = workspace_locked_publication_parent_matches(parent, parent, false);
    let capture = workspace_locked_publication_parent_matches(parent, WorkspacePublicationParent { capturing: true, ..parent }, true);
    let archive = workspace_locked_publication_parent_matches(parent, WorkspacePublicationParent { archive_pending: true, ..parent }, true);
    let runtime = workspace_locked_publication_parent_matches(parent, other, true);
    let ghost b = match &before.boot_id { Some(boot) => Some(boot@), None => None };
    let ghost a = match &after.boot_id { Some(boot) => Some(boot@), None => None };
    assert(exact && !home_changed && !capture && !archive && (runtime <==> (b, before.runtime_id@, before.runtime_version@, before.provision_generation, before.bound_at@) == (a, after.runtime_id@, after.runtime_version@, after.provision_generation, after.bound_at@))); // checks workspace_locked_publication_parent_result with create_workspace_guarded_publication_client::check_workspace_locked_publication_parent in create_workspace_guarded_publication::locked_parent_checks_every_authority_coordinate
}

pub fn check_workspace_rollback_fence(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is CreateWorkspace, lease_facts(lease).7 is Executing,
{
    let allowed = workspace_rollback_fence(WorkspaceStatus::Preparing, lease);
    let wrong_status = workspace_rollback_fence(WorkspaceStatus::Removing, lease);
    let ghost facts = lease_facts(lease);
    assert((allowed matches Some(plan) && (plan.status@, plan.kind@, plan.phase@, plan.rollback_phase@, plan.deadline_comparison@) == ("preparing"@, "create_workspace"@, "executing"@, "fencing_rollback"@, "$lte"@) && (plan.operation@, plan.member@, plan.fence, plan.deadline_at_ms) == (facts.0, facts.4, facts.2, facts.6)) && wrong_status is None); // checks workspace_rollback_fence_result with create_workspace_guarded_publication_client::check_workspace_rollback_fence in create_workspace_guarded_publication::workspace_rollback_guard_includes_exact_server_equality_and_lease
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

}
