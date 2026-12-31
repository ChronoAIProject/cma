use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn provider_object_frame(value: Option<(&str, &str)>) -> Option<(Seq<char>, Seq<char>)> {
    match value { Some((uid, version)) => Some((uid@, version@)), None => None }
}

pub open spec fn provider_object_frame_result(left: Option<(&str, &str)>, right: Option<(&str, &str)>,
    matched: bool) -> bool {
    matched <==> provider_object_frame(left) == provider_object_frame(right)
}

pub open spec fn receiver_resource_frame(value: ReceiverResource<'_>) -> (int, Seq<char>) {
    match value {
        ReceiverResource::Sandbox => (0int, Seq::empty()),
        ReceiverResource::Workspace(id) => (1int, id@),
        ReceiverResource::Agent(id) => (2int, id@),
    }
}

pub open spec fn receiver_quiescence_frame(value: ReceiverQuiescence<'_>) ->
    (int, Seq<char>, Seq<char>, Seq<char>, u64, Option<(Seq<char>, Seq<char>)>, Option<(Seq<char>, Seq<char>)>) {
    match value {
        ReceiverQuiescence::Allocation { id, claim, controller } =>
            (0int, id@, Seq::empty(), Seq::empty(), 0, provider_object_frame(claim), provider_object_frame(controller)),
        ReceiverQuiescence::AgentSlot { runtime, boot, slot, fence } =>
            (1int, runtime@, boot@, slot@, fence, None, None),
        ReceiverQuiescence::RetainedRuntime(identity) =>
            (2int, identity.runtime@, identity.boot@, identity.home@, 0, None, None),
    }
}

pub open spec fn receiver_claim_context_result(left: ReceiverClaim<'_>, right: ReceiverClaim<'_>,
    matched: bool) -> bool {
    matched <==> (left.sandbox@, left.generation, left.attempt,
        receiver_resource_frame(left.resource), receiver_quiescence_frame(left.target))
        == (right.sandbox@, right.generation, right.attempt,
            receiver_resource_frame(right.resource), receiver_quiescence_frame(right.target))
}

pub open spec fn revive_operation_renewal_result(observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>,
    admitted: bool) -> bool {
    let old = lease_facts(expected.lease);
    let new = lease_facts(observed.lease);
    let same_identity = (new.0, new.1, new.2, new.3, new.4, new.6, new.7)
        == (old.0, old.1, old.2, old.3, old.4, old.6, old.7);
    admitted <==> receiver_claim_context_result(observed, expected, true)
        && observed.epoch == expected.epoch && same_identity && old.5 <= new.5
}

pub open spec fn receiver_operation_expiry_result(phase: OpExecPhase, lease_until_ms: i64,
    deadline_at_ms: i64, server_now_ms: i64, result: Option<i64>) -> bool {
    match result {
        Some(expiry) => server_now_ms < expiry && expiry <= lease_until_ms
            && (phase is Executing ==> expiry <= deadline_at_ms)
            && (expiry == lease_until_ms || (phase is Executing && expiry == deadline_at_ms)),
        None => lease_until_ms <= server_now_ms || (phase is Executing && deadline_at_ms <= server_now_ms),
    }
}

}
