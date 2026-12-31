use cma_operation_runner::workspace::parent::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_workspace_parent_witness(
    original: WorkspaceParentWitness<'_>, observed: WorkspaceParentWitness<'_>,
) {
    let comparison = workspace_parent_witness(original, observed);
    assert(comparison is CheckOperation ==> ((original.runtime, observed.runtime) matches (Some(before), Some(after)) ==> before.bound_at@ == after.bound_at@)); // checks workspace_parent_witness_result with workspace_parent_client::check_workspace_parent_witness in workspace_parent::parent_witness_checks_every_runtime_field
    assert(comparison is Unrelated <==> original.sandbox_id@ != observed.sandbox_id@);
    assert(comparison is CheckOperation ==> original.owner@ == observed.owner@
        && original.status == observed.status
        && original.credential_generation == observed.credential_generation
        && original.runtime_high_water == observed.runtime_high_water);

    let baseline = WorkspaceParentWitness {
        sandbox_id: "sandbox", owner: "owner", status: SandboxStatus::Active,
        runtime: None, credential_generation: 9, runtime_high_water: 10,
    };
    let unchanged = workspace_parent_witness(baseline, baseline);
    assert(unchanged is CheckOperation);
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    let unrelated = workspace_parent_witness(baseline, WorkspaceParentWitness { sandbox_id: "foreign", ..baseline });
    assert(unrelated is Unrelated);
}

}
