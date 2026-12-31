use cma_gateway::setup_attestation::*;
use vstd::prelude::*;

verus! {
fn context_request() {
    let submitted = setup_context_request(Some(7));
    let fetched = setup_context_request::<u8>(None);
    assert((submitted matches SetupContextRequest::Submit(7)) && fetched is Fetch); // checks setup_context_request_rule with setup_attestation_client::context_request in bot_setup::setup_event_verification_preserves_scope_precedence_and_retained_snapshot
}


pub fn check_setup_reply_target_request(gateway: &str, reference: &str, credential: &str) {
    let offered = setup_reply_target_request(gateway, reference, credential);
    let literal = setup_reply_target_request("https://gateway.example", "admitted", "bearer");
    assert( // checks setup_reply_target_request_rule with setup_attestation_client::check_setup_reply_target_request in bot_setup::setup_reply_target_uses_the_admitted_reference_and_decodes_the_wire_reply
        offered.gateway@ == gateway@ && offered.reference@ == reference@ && offered.credential@ == credential@
        && literal.prefix@ == "/v1/events/"@ && literal.suffix@ == "/reply-target"@
        && literal.reference@ == "admitted"@ && literal.credential@ == "bearer"@ && literal.body@ == "{}"@
    );
}

pub fn check_setup_verified_event_fields() {
    let exact = setup_verified_event_fields(Some("telegram"), Some("time"));
    let no_platform = setup_verified_event_fields(None, Some("time"));
    let no_time = setup_verified_event_fields(Some("telegram"), None);
    assert( // checks setup_verified_event_fields_rule with setup_attestation_client::check_setup_verified_event_fields in bot_setup::setup_event_verification_preserves_scope_precedence_and_retained_snapshot
        exact is Some && exact->Some_0.0@ == "telegram"@ && exact->Some_0.1@ == "time"@
        && no_platform is None && no_time is None
    );
}

}
