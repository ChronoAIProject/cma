use cma_operation_runner::fenced_timeout::create_workspace_runtime::*;
use cma_sandbox_domain::{lease::{ActiveOpLease, lease_facts}, profiles::WorkspaceProfileRef, status::{SandboxStatus, WorkspaceStatus}, workspace_bootstrap::{BootstrapParent, BootstrapRuntime, BootstrapWorkspace, BootstrapUse, workspace_bootstrap_rule}};
use vstd::prelude::*;

verus! {

pub fn check_workspace_runtime_inspection(profiles: &[WorkspaceProfileRef])
    requires profiles@.len() > 0,
{
    let parent = BootstrapParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active, lifecycle: None, profiles: &[], credential_delivered: true };
    let child = BootstrapWorkspace { sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Preparing, profile_slot: None, profile_id: "profile", profile_revision: 1, has_work_lease: true, failed: false, removed: false };
    let runtime = BootstrapRuntime { high_water: 7, binding: Some((Some(7), Some("boot"))), home: Some((true, false)) };
    let policy = WorkspaceParentPolicy { parent, child, runtime, capturing: false, archive_pending: false };
    let active = workspace_runtime_inspection(policy);
    let archive = workspace_runtime_inspection(WorkspaceParentPolicy { archive_pending: true, ..policy });
    let retired = workspace_runtime_inspection(WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Retired, credential_delivered: false, ..parent }, ..policy });
    let capture = workspace_runtime_inspection(WorkspaceParentPolicy { capturing: true, ..policy });
    let wrong_owner = workspace_runtime_inspection(WorkspaceParentPolicy { child: BootstrapWorkspace { owner: "other", ..child }, ..policy });
    let retired_archive = workspace_runtime_inspection(WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Retired, credential_delivered: false, ..parent }, archive_pending: true, ..policy });
    let retiring = workspace_runtime_inspection(WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Retiring, ..parent }, ..policy });
    let retired_ready = workspace_runtime_inspection(WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Retired, ..parent }, child: BootstrapWorkspace { status: WorkspaceStatus::Ready, ..child }, ..policy });
    let profile = &profiles[0];
    let bootstrap = WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Provisioning, profiles, ..parent }, child: BootstrapWorkspace { profile_slot: Some(0), profile_id: profile.id.as_str(), profile_revision: profile.revision, ..child }, ..policy };
    let provisioning = workspace_runtime_inspection(bootstrap);
    let settled = WorkspaceParentPolicy { child: BootstrapWorkspace { status: WorkspaceStatus::Ready, has_work_lease: false, ..bootstrap.child }, ..bootstrap };
    let settled_bootstrap = workspace_runtime_inspection(settled);
    proof {
        reveal_strlit("owner"); reveal_strlit("other"); reveal_strlit("boot");
        assert(workspace_bootstrap_rule(bootstrap.parent,bootstrap.child,bootstrap.runtime,BootstrapUse::Inspect,true));
        assert(workspace_bootstrap_rule(settled.parent,settled.child,settled.runtime,BootstrapUse::Inspect,true));
    }
    assert((active is Inspect) && (archive is Inspect) && (provisioning is Inspect) && (settled_bootstrap is Inspect)); // checks workspace_runtime_inspection_result with create_workspace_runtime_client::check_workspace_runtime_inspection in create_workspace_runtime::workspace_runtime_inspection_keeps_retirement_priority_and_archive_behavior
    assert(retired is ParentRetired);
    assert(capture is NotReady);
    assert(wrong_owner is NotReady);
    assert(retired_archive is NotReady);
    assert(retiring is ParentRetired);
    assert(retired_ready is NotReady);
}

pub fn check_workspace_effect_parent_status(profiles: &[WorkspaceProfileRef])
    requires profiles@.len() > 0,
{
    let parent = BootstrapParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active, lifecycle: None, profiles: &[], credential_delivered: true };
    let child = BootstrapWorkspace { sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Preparing, profile_slot: None, profile_id: "profile", profile_revision: 1, has_work_lease: true, failed: false, removed: false };
    let runtime = BootstrapRuntime { high_water: 7, binding: Some((Some(7), Some("boot"))), home: Some((true, false)) };
    let policy = WorkspaceParentPolicy { parent, child, runtime, capturing: false, archive_pending: false };
    let accepted = workspace_effect_parent_status(policy);
    let archive = workspace_effect_parent_status(WorkspaceParentPolicy { archive_pending: true, ..policy });
    let capture = workspace_effect_parent_status(WorkspaceParentPolicy { capturing: true, ..policy });
    let uncredentialed = workspace_effect_parent_status(WorkspaceParentPolicy { parent: BootstrapParent { credential_delivered: false, ..parent }, ..policy });
    let profile = &profiles[0];
    let bootstrap = WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Provisioning, profiles, ..parent }, child: BootstrapWorkspace { profile_slot: Some(0), profile_id: profile.id.as_str(), profile_revision: profile.revision, ..child }, ..policy };
    let provisioning = workspace_effect_parent_status(bootstrap);
    let wrong_slot = workspace_effect_parent_status(WorkspaceParentPolicy { child: BootstrapWorkspace { profile_slot: None, ..bootstrap.child }, ..bootstrap });
    let paused = workspace_effect_parent_status(WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Paused, ..parent }, ..policy });
    proof { reveal_strlit("boot"); assert(workspace_bootstrap_rule(bootstrap.parent,bootstrap.child,bootstrap.runtime,BootstrapUse::Prepare,true)); }
    assert((accepted == Some(SandboxStatus::Active)) && (provisioning == Some(SandboxStatus::Provisioning))); // checks workspace_effect_parent_status_result with create_workspace_runtime_client::check_workspace_effect_parent_status in create_workspace_runtime::workspace_effect_parent_status_requires_current_delivered_authority
    assert(archive is None);
    assert(capture is None);
    assert(uncredentialed is None);
    assert(wrong_slot is None);
    assert(paused is None);
}

pub fn check_workspace_mutation_target(profiles: &[WorkspaceProfileRef])
    requires profiles@.len() > 0,
{
    let parent = BootstrapParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active, lifecycle: None, profiles: &[], credential_delivered: true };
    let child = BootstrapWorkspace { sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Preparing, profile_slot: None, profile_id: "profile", profile_revision: 1, has_work_lease: true, failed: false, removed: false };
    let runtime = BootstrapRuntime { high_water: 7, binding: Some((Some(7), Some("boot"))), home: Some((true, false)) };
    let policy = WorkspaceParentPolicy { parent, child, runtime, capturing: false, archive_pending: false };
    let good = workspace_mutation_target(policy, Some(11u64), 3);
    let foreign = workspace_mutation_target(WorkspaceParentPolicy { child: BootstrapWorkspace { sandbox_id: "foreign", ..child }, runtime: BootstrapRuntime { binding: None, ..runtime }, ..policy }, None::<u64>, 3);
    let missing = workspace_mutation_target(WorkspaceParentPolicy { runtime: BootstrapRuntime { binding: None, ..runtime }, ..policy }, Some(11u64), 3);
    let missing_home = workspace_mutation_target(policy, None::<u64>, 3);
    let zero_generation = workspace_mutation_target(WorkspaceParentPolicy { runtime: BootstrapRuntime { high_water: 0, binding: Some((Some(0), Some("boot"))), ..runtime }, ..policy }, Some(11u64), 3);
    let wrong_generation = workspace_mutation_target(WorkspaceParentPolicy { runtime: BootstrapRuntime { binding: Some((Some(8), Some("boot"))), ..runtime }, ..policy }, Some(11u64), 3);
    let empty_boot = workspace_mutation_target(WorkspaceParentPolicy { runtime: BootstrapRuntime { binding: Some((Some(7), Some(""))), ..runtime }, ..policy }, Some(11u64), 3);
    let released_home = workspace_mutation_target(WorkspaceParentPolicy { runtime: BootstrapRuntime { home: Some((true, true)), ..runtime }, ..policy }, Some(11u64), 3);
    let profile = &profiles[0];
    let bootstrap = WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Provisioning, profiles, ..parent }, child: BootstrapWorkspace { profile_slot: Some(0), profile_id: profile.id.as_str(), profile_revision: profile.revision, ..child }, ..policy };
    let provisioning = workspace_mutation_target(bootstrap, Some(11u64), 3);
    let invalid_bootstrap = workspace_mutation_target(WorkspaceParentPolicy { child: BootstrapWorkspace { profile_slot: None, ..bootstrap.child }, ..bootstrap }, Some(11u64), 3);
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); reveal_strlit("boot"); reveal_strlit(""); assert(workspace_bootstrap_rule(bootstrap.parent,bootstrap.child,bootstrap.runtime,BootstrapUse::Prepare,true)); }
    assert(good matches WorkspaceMutationTarget::Target { sandbox, generation: 7, boot, home: 11, originating_fence: 3 } && sandbox@ == "sandbox"@ && boot@ == "boot"@); // checks workspace_mutation_target_result with create_workspace_runtime_client::check_workspace_mutation_target in create_workspace_runtime::workspace_mutation_target_preserves_exact_receiver_and_refusal_order
    assert(foreign is Conflict);
    assert(missing is NotReady);
    assert(missing_home is NotReady);
    assert(zero_generation is NotReady);
    assert(wrong_generation is NotReady);
    assert(empty_boot is NotReady);
    assert(released_home is NotReady);
    assert(provisioning is Target);
    assert(invalid_bootstrap is Conflict);
}

pub fn check_workspace_effect_deadline(lease: &ActiveOpLease) {
    let deadline = workspace_effect_deadline(lease);
    let ghost facts = lease_facts(lease);
    assert((deadline is Some <==> facts.7 is Executing && facts.6 >= 0) && (deadline matches Some(value) ==> value as int == facts.6 as int)); // checks workspace_effect_deadline_result with create_workspace_runtime_client::check_workspace_effect_deadline in create_workspace_runtime::workspace_deadline_requires_executing_and_accepts_nonnegative_time
}


pub fn check_workspace_epoch_nanos() {
    let zero = workspace_epoch_nanos(Ok(0));
    let before = workspace_epoch_nanos(Err(1));
    let floor = workspace_epoch_nanos(Err(i128::MAX as u128 + 1));
    let over = workspace_epoch_nanos(Ok(i128::MAX as u128 + 1));
    assert(zero == Some(0i128) && before == Some(-1i128) && floor == Some(i128::MIN) && over is None); // checks workspace_epoch_nanos_result with create_workspace_runtime_client::check_workspace_epoch_nanos in create_workspace_runtime::workspace_epoch_sample_retains_before_epoch_and_bounds
}

pub fn check_workspace_effect_duration() {
    let equality = workspace_effect_duration(1,1_000_000);
    let before = workspace_effect_duration(1,999_999);
    let expired = workspace_effect_duration(1,1_000_001);
    let cross_epoch = workspace_effect_duration(0,-1);
    let too_far = workspace_effect_duration(0,i128::MIN);
    assert(equality == Some((0u64,0u32)) && before == Some((0u64,1u32)) && expired is None && cross_epoch == Some((0u64,1u32)) && too_far is None); // checks workspace_effect_duration_result with create_workspace_runtime_client::check_workspace_effect_duration in create_workspace_runtime::workspace_budget_preserves_deadline_equality_and_nanoseconds
}


pub fn check_workspace_budget_observation() {
    let early = workspace_budget_observation(3, 2_999_999, Some(1u64), 7u64);
    let equal = workspace_budget_observation(3, 3_000_000, Some(0u64), 7u64);
    let late = workspace_budget_observation::<u64,u64>(3, 3_000_001, None, 7);
    let late_with_duration = workspace_budget_observation(3, 3_000_001, Some(17u64), 7u64);
    let out_of_range = workspace_budget_observation::<u64,u64>(3, i128::MIN, None, 13);
    let no_equal_duration = workspace_budget_observation::<u64,u64>(3, 3_000_000, None, 19);
    assert(early == Ok(Some(1)) && equal == Ok(Some(0)) && late == Ok(None) && late_with_duration == Ok(None) && out_of_range == Err(13) && no_equal_duration == Err(19)); // checks workspace_budget_observation_result with create_workspace_runtime_client::check_workspace_budget_observation in create_workspace_runtime::workspace_budget_distinguishes_elapsed_and_invalid_duration
}

}
