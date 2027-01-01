use cma_sandbox_adapter::hosted_stale_turn_transport_policy::*;
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn route(qualified: bool, native: bool, direct: bool) {
    let actual = stale_turn_transport_allowed(qualified,native,direct);
    let good = stale_turn_transport_allowed(true,true,false);
    let unsupported = stale_turn_transport_allowed(true,true,true);
    let missing = stale_turn_transport_allowed(false,true,false);
    assert(actual == (qualified && native && !direct) && good && !unsupported && !missing); // checks stale_turn_transport_rule with stale_turn_transport::route in stale_turn_transport::stale_turn_authority_and_route_preserve_original_observations
}

pub fn owner(agent: &str, writer: u64, requested: &str, epoch: u64) {
    let actual = stale_turn_owner_matches(agent,writer,requested,epoch);
    proof { reveal_strlit("agent"); reveal_strlit("other"); }
    let exact = stale_turn_owner_matches("agent",7,"agent",7);
    let wrong_agent = stale_turn_owner_matches("agent",7,"other",7);
    let wrong_epoch = stale_turn_owner_matches("agent",7,"agent",8);
    assert(actual == (agent@ == requested@ && writer == epoch) && exact && !wrong_agent && !wrong_epoch); // checks stale_turn_owner_rule with stale_turn_transport::owner in stale_turn_transport::stale_turn_authority_and_route_preserve_original_observations
}

pub fn target(runtime: &str, sandbox: Option<&str>, requested: &str, expected_sandbox: &str) {
    let actual = stale_turn_target_matches(runtime,sandbox,requested,expected_sandbox);
    proof { reveal_strlit("runtime"); reveal_strlit("sandbox"); reveal_strlit("other"); }
    let exact = stale_turn_target_matches("runtime",Some("sandbox"),"runtime","sandbox");
    let unknown = stale_turn_target_matches("runtime",None,"runtime","sandbox");
    let other = stale_turn_target_matches("other",Some("sandbox"),"runtime","sandbox");
    assert(actual == (runtime@ == requested@ && (sandbox matches Some(id) && id@ == expected_sandbox@)) && exact && !unknown && !other); // checks stale_turn_target_rule with stale_turn_transport::target in stale_turn_transport::stale_turn_authority_and_route_preserve_original_observations
}

pub fn reply(status: u16) {
    let actual = stale_turn_reply_route(status);
    let last = stale_turn_reply_route(299);
    let after = stale_turn_reply_route(300);
    let absent = stale_turn_reply_route(404);
    let unsupported = stale_turn_reply_route(501);
    assert((match actual { // checks stale_turn_reply_rule with stale_turn_transport::reply in stale_turn_transport::stale_turn_response_and_evidence_limits_are_exact
        StaleTurnReplyRoute::Read => 200 <= status <= 299,
        StaleTurnReplyRoute::Unsupported => status == 404 || status == 501,
        StaleTurnReplyRoute::Unconfirmed => !(200 <= status <= 299) && status != 404 && status != 501,
    }) && last is Read && after is Unconfirmed && absent is Unsupported && unsupported is Unsupported);
}

pub fn request(operation: &str, stream: Option<&str>) {
    let actual = stale_turn_unwritten_request_allowed(operation,stream);
    let no_stream = stale_turn_unwritten_request_allowed(operation,None);
    let with_stream = stale_turn_unwritten_request_allowed(operation,Some("stream"));
    assert(actual == (provider_finality_digest_rule(operation.spec_bytes()) && stream is Some) && !no_stream && with_stream == provider_finality_digest_rule(operation.spec_bytes())); // checks stale_turn_unwritten_request_rule with stale_turn_transport::request in stale_turn_transport::unwritten_requires_digest_stream_and_exact_receipt
}

pub fn receipt(checked: bool, receipt: &str, operation: &str) {
    let actual = stale_turn_unwritten_receipt_allowed(checked,receipt,operation);
    proof { reveal_strlit("receipt"); reveal_strlit("other"); }
    let accepted = stale_turn_unwritten_receipt_allowed(true,"receipt","receipt");
    let unproved = stale_turn_unwritten_receipt_allowed(false,"receipt","receipt");
    let other = stale_turn_unwritten_receipt_allowed(true,"other","receipt");
    assert(actual == (checked && receipt@ == operation@) && accepted && !unproved && !other); // checks stale_turn_unwritten_receipt_rule with stale_turn_transport::receipt in stale_turn_transport::unwritten_requires_digest_stream_and_exact_receipt
}

pub fn action(stop: bool, status: u16) {
    let actual = stale_turn_action_status_allowed(stop,status);
    let stop_ok = stale_turn_action_status_allowed(true,202);
    let stop_wrong = stale_turn_action_status_allowed(true,200);
    let read_ok = stale_turn_action_status_allowed(false,200);
    let read_wrong = stale_turn_action_status_allowed(false,202);
    assert(actual == (if stop { status == 202 } else { status == 200 }) && stop_ok && !stop_wrong && read_ok && !read_wrong); // checks stale_turn_action_status_rule with stale_turn_transport::action in stale_turn_transport::stale_turn_response_and_evidence_limits_are_exact
}

pub fn bound(requested: usize, cap: usize) {
    let actual = stale_turn_evidence_bound(requested,cap);
    let under = stale_turn_evidence_bound(4095,4096);
    let over = stale_turn_evidence_bound(4097,4096);
    assert(actual == (if requested <= cap { requested } else { cap }) && under == 4095 && over == 4096); // checks stale_turn_evidence_bound_rule with stale_turn_transport::bound in stale_turn_transport::stale_turn_response_and_evidence_limits_are_exact
}

}
