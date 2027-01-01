use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn trace_alias_octet(byte: u8) -> bool {
    (48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95 || byte == 45 || byte == 46)
}

pub open spec fn trace_alias_rule(bytes: &[u8], result: bool) -> bool {
    result <==> (1 <= bytes@.len() <= 128 && forall|i: int| 0 <= i < bytes@.len() ==> trace_alias_octet(#[trigger] bytes@[i]))
}

pub open spec fn trace_route_rule(verb: &str, first: &str, api: &str, version: &str, collection: &str, id: Option<&str>, operation: Option<&str>, result: TracePath) -> bool {
    let absolute = first@.len() == 0 && api@ == "api"@ && version@ == "v2"@;
    let child = id is Some && id->Some_0@.len() > 0 && operation is Some;
    &&& (result is Events <==> absolute && verb@ == "GET"@ && collection@ == "responses"@ && child && operation->Some_0@ == "events"@)
    &&& (result is Submit <==> absolute && verb@ == "POST"@ && (
        (collection@ == "responses"@ && id is None && operation is None)
        || (collection@ == "agents"@ && child && operation->Some_0@ == "responses"@)))
}

pub open spec fn trace_event_rule(forwarded: bool, submit: bool, proof_present: bool, status: u16, mime: Option<&str>, result: TraceEvent) -> bool {
    let unavailable = forwarded && status == 503;
    &&& (result is PeerUnavailable <==> unavailable)
    &&& (result is Forwarded <==> forwarded && submit && status != 503)
    &&& (result is Submitted <==> !forwarded && submit)
    &&& (result is Opened <==> !submit && !proof_present && status == 200 && mime is Some && mime->Some_0@ == "text/event-stream"@)
    &&& (result is Silent <==> !unavailable && !submit && (proof_present || status != 200 || mime is None || mime->Some_0@ != "text/event-stream"@))
}

pub open spec fn branch_label_rule(decision: Decision, result: &'static str) -> bool {
    &&& (decision is AdmissionDecodeFailed ==> result@ == "admission_decode_failed"@)
    &&& (decision is PeerAdmissionDeadline ==> result@ == "peer_admission_deadline"@)
    &&& (decision is PeerTransportFailed ==> result@ == "peer_transport_failed"@)
    &&& (decision is SigningFailed ==> result@ == "peer_signing_failed"@)
    &&& (decision is PeerReachedNonowner ==> result@ == "peer_reached_nonowner"@)
    &&& (decision is MembershipUnavailable ==> result@ == "membership_unavailable"@)
    &&& (decision is PeerOwnerMismatch ==> result@ == "peer_owner_mismatch"@)
    &&& (decision is DestinationDeadline ==> result@ == "destination_deadline"@)
    &&& (decision is ObservationMemberUnavailable ==> result@ == "observation_member_unavailable"@)
    &&& (decision is DestinationUnavailable ==> result@ == "destination_unavailable"@)
    &&& (decision is IncarnationMissing ==> result@ == "agent_incarnation_missing"@)
    &&& (decision is CommandServiceMissing ==> result@ == "response_command_service_missing"@)
    &&& (decision is BodyBudget ==> result@ == "body_budget_unavailable"@)
    &&& (decision is CoordinatorNotReady ==> result@ == "coordinator_not_ready"@)
    &&& (decision is ServiceMissing ==> result@ == "observation_service_missing"@)
}

pub open spec fn trace_hop_rule(peer: bool, result: &'static str) -> bool {
    (peer ==> result@ == "receiving_peer"@) && (!peer ==> result@ == "ingress"@)
}

pub open spec fn trace_operation_rule(submit: bool, result: &'static str) -> bool {
    (submit ==> result@ == "response_submit"@) && (!submit ==> result@ == "response_events"@)
}
}
