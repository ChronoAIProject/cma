use cma_core_store::agent_access_requests::record_checks::{binding_matches, envelope_matches};
use vstd::prelude::*;

verus! {

pub fn check_request_envelope() {
    proof {
        reveal_strlit("request");
        reveal_strlit("foreign");
    }
    let correct = envelope_matches(Some("request"), "request");
    let foreign = envelope_matches(Some("foreign"), "request");
    let missing = envelope_matches(None, "request");
    assert(correct && !foreign && !missing); // checks request_envelope_identity with agent_access_record_checks_client::check_request_envelope in agent_access_worker::access_request_envelope_requires_the_exact_stored_identity
}

pub fn check_connection_binding() {
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("foreign");
    }
    let absent = binding_matches("sandbox", None, false, None);
    let intended = binding_matches("sandbox", Some(4), true, Some(("sandbox", 4)));
    let other_parent = binding_matches("sandbox", Some(4), true, Some(("foreign", 4)));
    let wrong_revision = binding_matches("sandbox", Some(5), true, Some(("sandbox", 4)));
    let no_connection = binding_matches("sandbox", Some(4), false, Some(("sandbox", 4)));
    assert(absent && intended && !other_parent && !wrong_revision && !no_connection); // checks connection_binding_identity with agent_access_record_checks_client::check_connection_binding in agent_access_worker::access_request_connection_binding_requires_exact_parent_and_scope
}

}
