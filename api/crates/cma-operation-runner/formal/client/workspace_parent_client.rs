use cma_operation_runner::workspace::parent::*;
use cma_sandbox_domain::{lease::{lease_facts, ActiveOpLease}, status::SandboxStatus};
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

pub fn check_workspace_parent_operation(
    original: Option<&ActiveOpLease>, observed: Option<&ActiveOpLease>,
) {
    let agrees = workspace_parent_operation_matches(original, observed);
    proof {
        let expected = match (original, observed) {
            (None, None) => true,
            (Some(before), Some(after)) => {
                let before = lease_facts(before);
                let after = lease_facts(after);
                before.0 == after.0 && before.1 == after.1 && before.2 == after.2
                    && before.4 == after.4 && before.6 == after.6 && before.7 == after.7
            }
            _ => false,
        };
        assert(agrees <==> expected); // checks workspace_parent_operation_result with workspace_parent_client::check_workspace_parent_operation in workspace_parent::parent_operation_requires_exact_custody_and_ignores_expiry
    }
}

}
