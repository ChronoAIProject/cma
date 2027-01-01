use cma_sandbox_domain::event::{check_event_identity, dated_event, EventKind};
use vstd::prelude::*;

verus! {

pub fn check_event_identity_result(id: &str, sequence: u64) {
    let result = check_event_identity(id, sequence);
    assert(result is Ok ==> sequence > 0); // checks check_event_identity_rule with durable_event_client::check_event_identity_result in durable_event::event_constructor_requires_exact_identity
    let valid = check_event_identity(" sandbox ", 1);
    let missing = check_event_identity("", 1);
    let zero = check_event_identity("sandbox", 0);
    proof {
        reveal_strlit(" sandbox ");
        reveal_strlit("");
        assert(!" sandbox "@[1].is_whitespace());
    }
    assert(valid is Ok && missing is Err && zero is Err);
}

pub fn check_dated_event_result(resource: String, sequence: u64, at: String) {
    let ghost original_id = resource@;
    let ghost original_time = at@;
    let result = dated_event(resource, sequence, at, EventKind::Created);
    assert(result.sequence == sequence); // checks dated_event_rule with durable_event_client::check_dated_event_result in durable_event::event_uses_the_original_envelope_fields
    assert(result.resource_id@ == original_id && result.at@ == original_time && result.kind is Created);
    let updated = dated_event("sandbox".to_owned(), 3, "time".to_owned(), EventKind::Updated);
    assert(updated.sequence == 3 && updated.at@ == "time"@ && updated.kind is Updated);
}

} // verus!
