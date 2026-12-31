use cma_sandbox_domain::lease::OpExecPhase;

use cma_operation_runner::receiver::{
    receiver_operation_expiry,
    provider_object_frame_matches, receiver_claim_context_matches, receiver_operation_renews,
    ReceiverClaim, ReceiverIdentity, ReceiverQuiescence, ReceiverResource,
};

verus! {

fn fixture_receiver_claim(lease: &ActiveOpLease) -> (claim: ReceiverClaim<'_>)
    ensures claim.epoch == 4, match claim.target {
        ReceiverQuiescence::Allocation { claim: Some((_, version)), .. } => version@ == "1"@,
        _ => false,
    }
{
    ReceiverClaim {
        sandbox: "sandbox", resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::Allocation { id: "allocation", claim: Some(("claim", "1")), controller: None },
        lease, epoch: 4, generation: 2, attempt: 1,
    }
}

pub fn check_provider_object_frame(left: Option<(&str, &str)>, right: Option<(&str, &str)>) {
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let different = provider_object_frame_matches(Some(("claim", "1")), Some(("claim", "2")));
    assert(!different); // checks provider_object_frame_result with check_provider_object_frame in receiver_cases::receiver_claim_requires_same_resource_and_complete_target
    let absent = provider_object_frame_matches(None, None);
    assert(absent);
    let result = provider_object_frame_matches(left, right);
    assert(result <==> match (left, right) {
        (Some((left_id, left_version)), Some((right_id, right_version))) =>
            left_id@ == right_id@ && left_version@ == right_version@,
        (None, None) => true,
        _ => false,
    });
}

pub fn check_receiver_claim_context(lease: &ActiveOpLease, left: ReceiverClaim<'_>, right: ReceiverClaim<'_>) {
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let original = fixture_receiver_claim(lease);
    let foreign = ReceiverClaim {
        target: ReceiverQuiescence::Allocation { id: "allocation", claim: Some(("claim", "2")), controller: None },
        ..original
    };
    let different = receiver_claim_context_matches(original, foreign);
    assert(!different); // checks receiver_claim_context_result with check_receiver_claim_context in receiver_cases::receiver_claim_requires_same_resource_and_complete_target
    let same = receiver_claim_context_matches(original, original);
    assert(same);
    let actual = receiver_claim_context_matches(left, right);
    assert(actual ==> left.sandbox@ == right.sandbox@ && left.generation == right.generation
        && left.attempt == right.attempt);
    assert(actual ==> match (left.resource, right.resource) {
        (ReceiverResource::Sandbox, ReceiverResource::Sandbox) => true,
        (ReceiverResource::Workspace(a), ReceiverResource::Workspace(b))
        | (ReceiverResource::Agent(a), ReceiverResource::Agent(b)) => a@ == b@,
        _ => false,
    });
    assert(actual ==> match (left.target, right.target) {
        (ReceiverQuiescence::RetainedRuntime(left), ReceiverQuiescence::RetainedRuntime(right)) =>
            left.boot@ == right.boot@ && left.home@ == right.home@,
        (ReceiverQuiescence::RetainedRuntime(_), _) => false,
        _ => true,
    });
}

pub fn check_revive_operation_renewal(lease: &ActiveOpLease, observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>) {
    proof { reveal_strlit("b"); reveal_strlit("x"); }
    let original = ReceiverClaim {
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity { runtime: "runtime", boot: "b", home: "home" }),
        ..fixture_receiver_claim(lease)
    };
    let other_boot = ReceiverClaim {
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity { runtime: "runtime", boot: "x", home: "home" }),
        ..original
    };
    let foreign = receiver_operation_renews(other_boot, original);
    assert(!foreign); // checks revive_operation_renewal_result with check_revive_operation_renewal in receiver_cases::revive_readback_requires_same_context_and_forward_lease
    let exact = receiver_operation_renews(original, original);
    assert(exact);
    let current = receiver_operation_renews(observed, expected);
    let ghost old = lease_facts(expected.lease);
    let ghost new = lease_facts(observed.lease);
    assert(current ==> observed.epoch == expected.epoch && observed.sandbox@ == expected.sandbox@
        && observed.generation == expected.generation && observed.attempt == expected.attempt);
    assert(current ==> new.5 >= old.5 && new.0 == old.0 && new.1 == old.1
        && new.2 == old.2 && new.3 == old.3 && new.4 == old.4 && new.6 == old.6 && new.7 == old.7);
    assert(current ==> match (expected.target, observed.target) {
        (ReceiverQuiescence::RetainedRuntime(expected), ReceiverQuiescence::RetainedRuntime(observed)) =>
            expected.boot@ == observed.boot@,
        (ReceiverQuiescence::RetainedRuntime(_), _) => false,
        _ => true,
    });
}

pub fn check_receiver_operation_expiry(phase: OpExecPhase, lease: i64, budget: i64, now: i64) {
    let expired = receiver_operation_expiry(OpExecPhase::Executing, 120, 100, 100);
    assert(expired is None); // checks receiver_operation_expiry_result with check_receiver_operation_expiry in receiver_cases::receiver_expiry_uses_the_budget_only_while_executing
    let rollback = receiver_operation_expiry(OpExecPhase::FencingRollback, 120, 100, 100);
    assert(rollback == Some(120i64));
    let custody = receiver_operation_expiry(phase, lease, budget, now);
    if let Some(expiry) = custody {
        assert(expiry > now && expiry <= lease);
        assert(phase is Executing ==> expiry <= budget && (expiry == budget || expiry == lease));
        assert(phase is FencingRollback ==> expiry == lease);
    } else {
        assert(lease <= now || (phase is Executing && budget <= now));
    }
}

}
