use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::profiles::WorkspaceProfileRef;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use cma_sandbox_domain::workspace_bootstrap::*;
use cma_types::WorkspaceProfileId;
use vstd::prelude::*;

verus! {

pub fn check_create_lease_id_rule(operation: &[u8], sandbox: &[u8]) {
    let result = is_create_lease_id(operation, sandbox);
    assert(result ==> operation@.len() == sandbox@.len() + 7); // checks create_lease_id_rule with check_create_lease_id_rule in workspace_bootstrap::create_lease_names_exact_sandbox
    let matched: &[u8] = &[99_u8, 114, 101, 97, 116, 101, 58, 115];
    let mismatched: &[u8] = &[99_u8, 114, 101, 97, 116, 101, 58, 116];
    let target: &[u8] = &[115_u8];
    assert(matched@ =~= seq![99_u8, 114, 101, 97, 116, 101, 58, 115]);
    assert(target@ =~= seq![115_u8]);
    assert(matched@ =~= seq![99_u8, 114, 101, 97, 116, 101, 58] + target@);
    assert(mismatched@[7] != target@[0]);
    let accepted = is_create_lease_id(matched, target);
    assert(accepted);
    let refused = is_create_lease_id(mismatched, target);
    assert(!refused);
}

pub fn check_lifecycle_bootstrap_rule(
    status: SandboxStatus, sandbox: &[u8], requested: &str, retained: Option<LifecycleBootstrap<'_>>,
) {
    let result = lifecycle_bootstrap_allows(status, sandbox, requested, retained);
    assert(result ==> retained.is_some() && retained.unwrap().origin_operation@ == requested@ && retained.unwrap().lease.unwrap().1 == OpExecPhase::Executing); // checks lifecycle_bootstrap_rule with check_lifecycle_bootstrap_rule in workspace_bootstrap::lifecycle_bootstrap_requires_live_create
    let operation: &[u8] = &[99_u8, 114, 101, 97, 116, 101, 58, 115];
    let sandbox: &[u8] = &[115_u8];
    assert(operation@ =~= seq![99_u8, 114, 101, 97, 116, 101, 58, 115]);
    assert(sandbox@ =~= seq![115_u8]);
    assert(operation@ =~= seq![99_u8, 114, 101, 97, 116, 101, 58] + sandbox@);
    let exact = LifecycleBootstrap {
        origin_operation: "start",
        lease: Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, operation)),
        has_suspension: false, retired: false, failed: false,
    };
    let accepted = lifecycle_bootstrap_allows(SandboxStatus::Provisioning, sandbox, "start", Some(exact));
    let refused = lifecycle_bootstrap_allows(SandboxStatus::Active, sandbox, "start", Some(exact));
    assert(accepted && !refused);
}

pub fn check_workspace_profile_slot_rule(
    profiles: &[WorkspaceProfileRef], index: Option<u16>, id: &str, revision: u32,
) {
    let result = workspace_profile_slot_matches(profiles, index, id, revision);
    assert(result && index.is_some() ==> index.unwrap() < profiles@.len() && profiles@[index.unwrap() as int].revision == revision); // checks workspace_profile_slot_rule with check_workspace_profile_slot_rule in workspace_bootstrap::profile_slot_requires_id_and_revision
    proof { reveal_strlit("other"); reveal_strlit("expected"); }
    let mut profiles = Vec::new();
    profiles.push(WorkspaceProfileRef { id: WorkspaceProfileId("other".to_owned()), revision: 8 });
    profiles.push(WorkspaceProfileRef { id: WorkspaceProfileId("expected".to_owned()), revision: 9 });
    let retained = profiles.as_slice();
    assert(retained@[1].revision == 9 && retained@[1].id.0@ == "expected"@);
    let accepted = workspace_profile_slot_matches(retained, Some(1), "expected", 9);
    assert(accepted);
    let refused = workspace_profile_slot_matches(retained, Some(1), "expected", 8);
    assert(!refused);
}

pub fn check_workspace_bootstrap_rule(
    parent: BootstrapParent<'_>, child: BootstrapWorkspace<'_>, runtime: BootstrapRuntime<'_>,
    usage: BootstrapUse,
) {
    let ghost status = child.status;
    let ghost owner = child.owner;
    let result = workspace_bootstrap_allows(parent, child, runtime, usage);
    assert(result ==> parent.owner@ == owner@ && runtime.home == Some((true, false)) && (usage == BootstrapUse::Prepare ==> status == WorkspaceStatus::Preparing)); // checks workspace_bootstrap_rule with check_workspace_bootstrap_rule in workspace_bootstrap::ready_replays_inspection_but_cannot_prepare
    proof { reveal_strlit("boot"); }
    let profiles = [WorkspaceProfileRef { id: WorkspaceProfileId("expected".to_owned()), revision: 9 }];
    let parent = BootstrapParent {
        sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Provisioning, lifecycle: None,
        profiles: &profiles, credential_delivered: true,
    };
    let child = BootstrapWorkspace {
        sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Ready, profile_slot: Some(0),
        profile_id: "expected", profile_revision: 9, has_work_lease: false, failed: false, removed: false,
    };
    let runtime = BootstrapRuntime { high_water: 7, binding: Some((Some(7), Some("boot"))), home: Some((true, false)) };
    let inspection = workspace_bootstrap_allows(parent, child, runtime, BootstrapUse::Inspect);
    let child = BootstrapWorkspace {
        sandbox_id: "sandbox", owner: "owner", status: WorkspaceStatus::Ready, profile_slot: Some(0),
        profile_id: "expected", profile_revision: 9, has_work_lease: false, failed: false, removed: false,
    };
    let prepare = workspace_bootstrap_allows(parent, child, runtime, BootstrapUse::Prepare);
    assert(inspection && !prepare);
}


pub fn check_workspace_bootstrap_lineage(
    parent: BootstrapParent<'_>, child: BootstrapWorkspace<'_>,
) {
    let ghost owner = child.owner;
    let ghost child_id = child.sandbox_id;
    let ghost slot = child.profile_slot;
    let ghost status = child.status;
    let parent_id = parent.sandbox_id;
    let parent_owner = parent.owner;
    let result = workspace_bootstrap_lineage(parent, child);
    assert(result ==> owner@ == parent_owner@ && child_id@ == parent_id@ && slot.is_some()); // checks workspace_bootstrap_lineage_rule with check_workspace_bootstrap_lineage in workspace_bootstrap::workspace_lineage_keeps_the_exact_profile
    assert(result ==> status is Preparing || status is Ready);
}

pub fn check_workspace_preparation_deferred(
    parent: BootstrapParent<'_>, child: BootstrapWorkspace<'_>, recovery_present: bool,
    runtime_present: bool,
) {
    let credential = parent.credential_delivered;
    let deferred = workspace_preparation_deferred(parent, child, recovery_present, runtime_present);
    assert(deferred ==> !recovery_present); // checks workspace_preparation_deferred_rule with check_workspace_preparation_deferred in workspace_bootstrap::workspace_preparation_defers_only_before_runtime_delivery
    assert(deferred ==> !(credential && runtime_present));
}

}
