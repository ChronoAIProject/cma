use cma_core_store::agent_access_requests::{record_checks::{
    binding_matches, envelope_matches, runtime_custody_is_valid, HotRuntimeEvidence,
}, AgentAccessPhase};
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


pub fn check_runtime_custody() {
    use AgentAccessPhase::*;
    let hot = HotRuntimeEvidence {
        next_authority: 2, provision_generation: Some(3),
        delivered_runtime_matches_or_absent: true,
    };
    let hot_grant = runtime_custody_is_valid(Updating, Some(0), false, false, true, Some(hot));
    let lost_hot_grant = runtime_custody_is_valid(Updating, Some(0), false, false, true, None);
    let revived = runtime_custody_is_valid(Failed, Some(1), true, true, true, None);
    let zero_fence = runtime_custody_is_valid(Failed, Some(0), true, true, true, None);
    let no_revive = runtime_custody_is_valid(Failed, Some(1), true, false, true, None);
    assert(hot_grant && !lost_hot_grant && revived && !zero_fence && !no_revive); // checks runtime_custody_matches with agent_access_record_checks_client::check_runtime_custody in agent_access_worker::access_request_runtime_custody_requires_exact_hot_or_cold_evidence
}

}
