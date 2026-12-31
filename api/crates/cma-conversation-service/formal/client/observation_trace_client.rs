use cma_conversation_service::observation_trace::{
    trace_alias, trace_route, trace_event, branch_label, trace_hop, trace_operation,
    Decision, TracePath, TraceEvent,
};

verus! {

pub fn check_trace_alias(bytes: &[u8]) {
    let actual = trace_alias(bytes);
    let sample0 = trace_alias(&[65u8, 46, 90, 95, 51]);
    let sample1 = trace_alias(&[47u8]);
    let sample2 = trace_alias(&[]);
    assert(sample0 && !sample1 && !sample2 && (actual ==> 1 <= bytes@.len() <= 128)); // checks trace_alias_rule with check_trace_alias in observation_trace_boundaries
}

pub fn check_trace_route(verb: &str, first: &str, api: &str, version: &str, collection: &str, id: Option<&str>, operation: Option<&str>) {
    let actual = trace_route(verb, first, api, version, collection, id, operation);
    proof { reveal_strlit(""); reveal_strlit("a"); reveal_strlit("GET"); reveal_strlit("POST"); reveal_strlit("api"); reveal_strlit("v2"); reveal_strlit("responses"); reveal_strlit("events"); reveal_strlit("agents"); }
    let normal = trace_route("POST", "", "api", "v2", "responses", None, None);
    let nested = trace_route("POST", "", "api", "v2", "agents", Some("a"), Some("responses"));
    let get = trace_route("GET", "", "api", "v2", "responses", Some("a"), Some("events"));
    let empty = trace_route("GET", "", "api", "v2", "responses", Some(""), Some("events"));
    assert(normal is Submit && nested is Submit && get is Events && empty is Ignore && (actual is Events ==> verb@ == "GET"@ && operation is Some && operation->Some_0@ == "events"@) && (actual is Submit ==> verb@ == "POST"@)); // checks trace_route_rule with check_trace_route in observation_trace_boundaries
}

pub fn check_trace_event(forwarded: bool, submit: bool, proof_present: bool, status: u16, mime: Option<&str>) {
    let actual = trace_event(forwarded, submit, proof_present, status, mime);
    proof { reveal_strlit("text/event-stream"); }
    let refused = trace_event(true, true, false, 503, None);
    let forwarded_submit = trace_event(true, true, false, 200, None);
    let local_submit = trace_event(false, true, true, 503, None);
    let events = trace_event(false, false, false, 200, Some("text/event-stream"));
    let private = trace_event(false, false, true, 200, Some("text/event-stream"));
    assert(refused is PeerUnavailable && forwarded_submit is Forwarded && local_submit is Submitted && events is Opened && private is Silent && (actual is PeerUnavailable <==> forwarded && status == 503) && (actual is Opened ==> !submit && !proof_present && status == 200)); // checks trace_event_rule with check_trace_event in observation_trace_boundaries
}

pub fn check_branch_label(decision: Decision) {
    let actual = branch_label(decision);
    proof { reveal_strlit("observation_service_missing"); reveal_strlit("coordinator_not_ready"); reveal_strlit("body_budget_unavailable"); reveal_strlit("response_command_service_missing"); reveal_strlit("agent_incarnation_missing"); reveal_strlit("destination_unavailable"); reveal_strlit("observation_member_unavailable"); reveal_strlit("destination_deadline"); reveal_strlit("peer_owner_mismatch"); reveal_strlit("membership_unavailable"); reveal_strlit("peer_reached_nonowner"); reveal_strlit("peer_signing_failed"); reveal_strlit("peer_transport_failed"); reveal_strlit("peer_admission_deadline"); reveal_strlit("admission_decode_failed"); }
    let value0 = branch_label(Decision::ServiceMissing);
    let value1 = branch_label(Decision::CoordinatorNotReady);
    let value2 = branch_label(Decision::BodyBudget);
    let value3 = branch_label(Decision::CommandServiceMissing);
    let value4 = branch_label(Decision::IncarnationMissing);
    let value5 = branch_label(Decision::DestinationUnavailable);
    let value6 = branch_label(Decision::ObservationMemberUnavailable);
    let value7 = branch_label(Decision::DestinationDeadline);
    let value8 = branch_label(Decision::PeerOwnerMismatch);
    let value9 = branch_label(Decision::MembershipUnavailable);
    let value10 = branch_label(Decision::PeerReachedNonowner);
    let value11 = branch_label(Decision::SigningFailed);
    let value12 = branch_label(Decision::PeerTransportFailed);
    let value13 = branch_label(Decision::PeerAdmissionDeadline);
    let value14 = branch_label(Decision::AdmissionDecodeFailed);
    assert(value0@ == "observation_service_missing"@ && value1@ == "coordinator_not_ready"@ && value2@ == "body_budget_unavailable"@ && value3@ == "response_command_service_missing"@ && value4@ == "agent_incarnation_missing"@ && value5@ == "destination_unavailable"@ && value6@ == "observation_member_unavailable"@ && value7@ == "destination_deadline"@ && value8@ == "peer_owner_mismatch"@ && value9@ == "membership_unavailable"@ && value10@ == "peer_reached_nonowner"@ && value11@ == "peer_signing_failed"@ && value12@ == "peer_transport_failed"@ && value13@ == "peer_admission_deadline"@ && value14@ == "admission_decode_failed"@ && (decision is ServiceMissing ==> actual@ == "observation_service_missing"@)); // checks branch_label_rule with check_branch_label in observation_trace_boundaries
}

pub fn check_trace_hop(peer: bool) {
    let actual = trace_hop(peer);
    proof { reveal_strlit("receiving_peer"); reveal_strlit("ingress"); }
    let yes = trace_hop(true);
    let no = trace_hop(false);
    assert(yes@ == "receiving_peer"@ && no@ == "ingress"@ && actual@ == if peer { "receiving_peer"@ } else { "ingress"@ }); // checks trace_hop_rule with check_trace_hop in observation_trace_boundaries
}

pub fn check_trace_operation(submit: bool) {
    let actual = trace_operation(submit);
    proof { reveal_strlit("response_submit"); reveal_strlit("response_events"); }
    let yes = trace_operation(true);
    let no = trace_operation(false);
    assert(yes@ == "response_submit"@ && no@ == "response_events"@ && actual@ == if submit { "response_submit"@ } else { "response_events"@ }); // checks trace_operation_rule with check_trace_operation in observation_trace_boundaries
}
}
