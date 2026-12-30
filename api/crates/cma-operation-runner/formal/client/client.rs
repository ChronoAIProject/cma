use cma_operation_runner::claim::*;
use vstd::prelude::*;

verus! {

pub fn check_workspace_probe() {
    let present = WorkspaceProbe {
        operation_present: true,
        preparing: true,
        resolved_commit_present: false,
        prepare_recovery_present: false,
        attempts: 0,
        custody: ProbeCustody::Mongo { staged_work_fence: 1, binding_matches: Some(false) },
    };
    let mismatched = workspace_probe(present);
    assert(mismatched is Decline); // checks workspace_probe_result with check_workspace_probe in probe_checks_first_preparation_and_binding_before_decode

    let undecoded = workspace_probe(WorkspaceProbe {
        custody: ProbeCustody::Mongo { staged_work_fence: 7, binding_matches: None },
        ..present
    });
    assert(undecoded is Decode);
    let absent = workspace_probe(WorkspaceProbe {
        operation_present: false,
        custody: ProbeCustody::Memory { work_lease_present: false, next_work_fence: 1 },
        ..present
    });
    assert(absent is Start);
}

pub fn check_workspace_claim() {
    let input = WorkspaceClaim {
        is_create_workspace: true,
        incumbent_holder: "workspace-admission",
        requesting_holder: "worker",
        lease_until_ms: 7000,
        now_ms: 7000,
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: true, deadline_at_ms: 187000, budget_ms: 180000,
        },
    };
    proof {
        reveal_strlit("workspace-admission");
        reveal_strlit("worker");
    }
    let present_origin = workspace_claim(input);
    assert(present_origin is Decline); // checks workspace_claim_result with check_workspace_claim in claim_checks_store_policy_and_canonical_admission

    let admitted = workspace_claim(WorkspaceClaim {
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: false, deadline_at_ms: 187000, budget_ms: 180000,
        },
        ..input
    });
    assert(admitted is Transfer);
    let live_same = WorkspaceClaim { now_ms: 6999, requesting_holder: input.incumbent_holder, ..input };
    let memory = workspace_claim(WorkspaceClaim { custody: ClaimCustody::Memory, ..live_same });
    assert(memory is Resume);
    let mongo = workspace_claim(WorkspaceClaim { custody: ClaimCustody::MongoBound, ..live_same });
    assert(mongo is Decline);
    let overflow = workspace_claim(WorkspaceClaim {
        lease_until_ms: i64::MIN,
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: false, deadline_at_ms: i64::MAX, budget_ms: 180000,
        },
        ..input
    });
    assert(overflow is Decline);
}

}

include!("workspace_client.rs");

include!("removal_client.rs");

include!("fenced_timeout_client.rs");

include!("ownership_client.rs");

include!("receiver_maintenance_client.rs");
