use cma_operation_runner::fenced_timeout::{create_workspace_readiness::*, create_workspace_rules::WorkspaceParentAuthority, create_workspace_runtime::WorkspaceParentPolicy};
use cma_operation_runner::workspace::parent::WorkspaceParentWitness;
use cma_sandbox_domain::{status::{SandboxStatus, WorkspaceStatus}, workspace_bootstrap::{BootstrapParent, BootstrapRuntime, BootstrapWorkspace}};
use vstd::prelude::*;

verus! {

pub fn check_workspace_runtime_parent_read() {
    let absent = workspace_runtime_parent_read::<u64,u64>(Ok(None));
    let unavailable = workspace_runtime_parent_read::<u64,u64>(Err(9));
    let found = workspace_runtime_parent_read::<u64,u64>(Ok(Some(7)));
    assert(absent is Missing && unavailable is StoreUnavailable && (found matches WorkspaceRuntimeParentRead::Found(7))); // checks workspace_runtime_parent_read_result with create_workspace_readiness_client::check_workspace_runtime_parent_read in create_workspace_readiness::runtime_parent_read_distinguishes_absence_and_store_failure
}

pub fn check_workspace_runtime_authority_read() {
    let expired = workspace_runtime_authority_read::<u64,u64>(Err(9));
    let current = workspace_runtime_authority_read::<u64,u64>(Ok(7));
    assert(expired is Expired && (current matches WorkspaceRuntimeAuthorityRead::Current(7))); // checks workspace_runtime_authority_read_result with create_workspace_readiness_client::check_workspace_runtime_authority_read in create_workspace_readiness::runtime_authority_read_preserves_exact_roster_or_expiry
}

pub fn check_workspace_runtime_readiness() {
    let witness = WorkspaceParentWitness { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Retired, runtime: None, credential_generation: 7, runtime_high_water: 9 };
    let current = WorkspaceParentAuthority { witness, lease: None };
    let foreign = WorkspaceParentAuthority { witness: WorkspaceParentWitness { sandbox_id: "foreign", ..witness }, ..current };
    let changed = WorkspaceParentAuthority { witness: WorkspaceParentWitness { credential_generation: 8, ..witness }, ..current };
    let parent = BootstrapParent { sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Retired, lifecycle: None, profiles: &[], credential_delivered: false };
    let child = BootstrapWorkspace { sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Preparing, profile_slot: None, profile_id: "profile", profile_revision: 1, has_work_lease: true, failed: false, removed: false };
    let runtime = BootstrapRuntime { high_water: 9, binding: None, home: None };
    let policy = WorkspaceParentPolicy { parent, child, runtime, capturing: false, archive_pending: false };
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    let entries = vec![None, Some(foreign), Some(current), Some(changed)];
    let drift = workspace_runtime_readiness(entries.as_slice(), current, policy);
    let clear = vec![None, Some(foreign), Some(current)];
    let retired = workspace_runtime_readiness(clear.as_slice(), current, policy);
    let capture = workspace_runtime_readiness(clear.as_slice(), current, WorkspaceParentPolicy { capturing: true, ..policy });
    let early = vec![Some(changed), None, Some(foreign), Some(current)];
    let early_capture = workspace_runtime_readiness(early.as_slice(), current, WorkspaceParentPolicy { capturing: true, ..policy });
    let active_parent = WorkspaceParentAuthority { witness: WorkspaceParentWitness { status: SandboxStatus::Active, ..witness }, ..current };
    let active = workspace_runtime_readiness(&[Some(active_parent)], active_parent, WorkspaceParentPolicy { parent: BootstrapParent { status: SandboxStatus::Active, credential_delivered: true, ..parent }, ..policy });
    assert(drift is ParentChanged && early_capture is ParentChanged && retired is ParentRetired && capture is NotReady && active is Inspect); // checks workspace_runtime_readiness_result with create_workspace_readiness_client::check_workspace_runtime_readiness in create_workspace_readiness::later_changed_parent_wins_over_retired_or_not_ready
}

}
