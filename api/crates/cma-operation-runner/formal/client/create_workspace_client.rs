use cma_operation_runner::fenced_timeout::create_workspace_rules::*;
use cma_operation_runner::workspace::parent::WorkspaceParentWitness;
use cma_sandbox_domain::{lease::{ActiveOpLease, lease_facts}, status::SandboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_workspace_parent_authority(before: &ActiveOpLease, after: &ActiveOpLease) {
    let witness = WorkspaceParentWitness {
        sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active,
        runtime: None, credential_generation: 9, runtime_high_water: 10,
    };
    let current = WorkspaceParentAuthority { witness, lease: Some(after) };
    let original = WorkspaceParentAuthority { witness, lease: Some(before) };
    let no_lease = WorkspaceParentAuthority { lease: None, ..current };
    let foreign = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness { sandbox_id: "foreign", ..witness },
        ..no_lease
    };
    let changed = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness { runtime_high_water: 11, ..witness },
        ..current
    };
    let unrelated = workspace_parent_authority_changed(foreign, current);
    let snapshot = workspace_parent_authority_changed(changed, current);
    let missing_lease = workspace_parent_authority_changed(no_lease, current);
    let same = workspace_parent_authority_changed(current, current);
    let compared = workspace_parent_authority_changed(original, current);
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    let ghost a = lease_facts(before);
    let ghost b = lease_facts(after);
    assert(!unrelated && snapshot && missing_lease && !same && (compared <==> (a.0, a.1, a.2, a.4, a.6, a.7) != (b.0, b.1, b.2, b.4, b.6, b.7))); // checks workspace_parent_authority_result with create_workspace_client::check_workspace_parent_authority in create_workspace::parent_authority_preserves_snapshot_and_numbered_custody
}

pub fn check_workspace_parent_fold() {
    let witness = WorkspaceParentWitness {
        sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active,
        runtime: None, credential_generation: 9, runtime_high_water: 10,
    };
    let current = WorkspaceParentAuthority { witness, lease: None };
    let foreign = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness { sandbox_id: "foreign", ..witness }, ..current
    };
    let changed = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness { credential_generation: 10, ..witness }, ..current
    };
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    let entries = vec![None, Some(foreign), Some(current), Some(changed)];
    let late = workspace_parent_authority_fold(entries.as_slice(), current);
    let early_entries = vec![Some(changed), None, Some(foreign), Some(current)];
    let early = workspace_parent_authority_fold(early_entries.as_slice(), current);
    let clear_entries = vec![None, Some(foreign), Some(current)];
    let clear = workspace_parent_authority_fold(clear_entries.as_slice(), current);
    let empty = workspace_parent_authority_fold(&[], current);
    assert(late && early && !clear && !empty); // checks workspace_parent_fold_result with create_workspace_client::check_workspace_parent_fold in create_workspace::parent_authority_fold_checks_the_entire_roster
}

}
