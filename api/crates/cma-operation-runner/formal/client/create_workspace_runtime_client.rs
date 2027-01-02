use cma_operation_runner::fenced_timeout::create_workspace_runtime::*;
use cma_sandbox_domain::{lease::{ActiveOpLease, lease_facts}, status::{SandboxStatus, WorkspaceStatus}, workspace_bootstrap::{BootstrapParent, BootstrapRuntime, BootstrapWorkspace}};
use vstd::prelude::*;

verus! {

pub fn check_workspace_runtime_inspection() {
    let parent = BootstrapParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active, lifecycle: None, profiles: &[], credential_delivered: true };
    let child = BootstrapWorkspace { sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Preparing, profile_slot: None, profile_id: "profile", profile_revision: 1, has_work_lease: true, failed: false, removed: false };
    let runtime = BootstrapRuntime { high_water: 7, binding: Some((Some(7), Some("boot"))), home: Some((true, false)) };
    let policy = WorkspaceParentPolicy { parent, child, runtime, capturing: false, archive_pending: false };
    let active = workspace_runtime_inspection(policy);
    let archive = workspace_runtime_inspection(WorkspaceParentPolicy { archive_pending: true, ..policy });
    let retired = workspace_runtime_inspection(WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Retired, credential_delivered: false, ..parent }, ..policy });
    let capture = workspace_runtime_inspection(WorkspaceParentPolicy { capturing: true, ..policy });
    let wrong_owner = workspace_runtime_inspection(WorkspaceParentPolicy { child: BootstrapWorkspace { owner: "other", ..child }, ..policy });
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    assert(active is Inspect && archive is Inspect && retired is ParentRetired && capture is NotReady && wrong_owner is NotReady); // checks workspace_runtime_inspection_result with create_workspace_runtime_client::check_workspace_runtime_inspection in create_workspace_runtime::workspace_runtime_inspection_keeps_retirement_priority_and_archive_behavior
}

pub fn check_workspace_effect_parent_status() {
    let parent = BootstrapParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active, lifecycle: None, profiles: &[], credential_delivered: true };
    let child = BootstrapWorkspace { sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Preparing, profile_slot: None, profile_id: "profile", profile_revision: 1, has_work_lease: true, failed: false, removed: false };
    let runtime = BootstrapRuntime { high_water: 7, binding: Some((Some(7), Some("boot"))), home: Some((true, false)) };
    let policy = WorkspaceParentPolicy { parent, child, runtime, capturing: false, archive_pending: false };
    let accepted = workspace_effect_parent_status(policy);
    let archive = workspace_effect_parent_status(WorkspaceParentPolicy { archive_pending: true, ..policy });
    let capture = workspace_effect_parent_status(WorkspaceParentPolicy { capturing: true, ..policy });
    let uncredentialed = workspace_effect_parent_status(WorkspaceParentPolicy { parent: BootstrapParent { credential_delivered: false, ..parent }, ..policy });
    assert(accepted == Some(SandboxStatus::Active) && archive is None && capture is None && uncredentialed is None); // checks workspace_effect_parent_status_result with create_workspace_runtime_client::check_workspace_effect_parent_status in create_workspace_runtime::workspace_effect_parent_status_requires_current_delivered_authority
}

pub fn check_workspace_mutation_target() {
    let parent = BootstrapParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active, lifecycle: None, profiles: &[], credential_delivered: true };
    let child = BootstrapWorkspace { sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Preparing, profile_slot: None, profile_id: "profile", profile_revision: 1, has_work_lease: true, failed: false, removed: false };
    let runtime = BootstrapRuntime { high_water: 7, binding: Some((Some(7), Some("boot"))), home: Some((true, false)) };
    let policy = WorkspaceParentPolicy { parent, child, runtime, capturing: false, archive_pending: false };
    let good = workspace_mutation_target(policy, Some(11u64), 3);
    let foreign = workspace_mutation_target(WorkspaceParentPolicy { child: BootstrapWorkspace { sandbox_id: "foreign", ..child }, runtime: BootstrapRuntime { binding: None, ..runtime }, ..policy }, None::<u64>, 3);
    let missing = workspace_mutation_target(WorkspaceParentPolicy { runtime: BootstrapRuntime { binding: None, ..runtime }, ..policy }, Some(11u64), 3);
    let missing_home = workspace_mutation_target(policy, None::<u64>, 3);
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); reveal_strlit("boot"); }
    assert((good matches WorkspaceMutationTarget::Target { sandbox, generation: 7, boot, home: 11, originating_fence: 3 } && sandbox@ == "sandbox"@ && boot@ == "boot"@) && foreign is Conflict && missing is NotReady && missing_home is NotReady); // checks workspace_mutation_target_result with create_workspace_runtime_client::check_workspace_mutation_target in create_workspace_runtime::workspace_mutation_target_preserves_exact_receiver_and_refusal_order
}

pub fn check_workspace_effect_deadline(lease: &ActiveOpLease) {
    let deadline = workspace_effect_deadline(lease);
    let ghost facts = lease_facts(lease);
    assert((deadline is Some <==> facts.7 is Executing && facts.6 >= 0) && (deadline matches Some(value) ==> value as int == facts.6 as int)); // checks workspace_effect_deadline_result with create_workspace_runtime_client::check_workspace_effect_deadline in create_workspace_runtime::workspace_deadline_requires_executing_and_accepts_nonnegative_time
}

}
