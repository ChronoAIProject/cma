use cma_conversation_service::external_event_read_policy::*;
use vstd::prelude::*;

verus! {

pub fn retained_binding_refuses_absence_and_other_binding() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let exact = event_binding_matches("owner", Some(("owner", 33u64)));
    let other = event_binding_matches("owner", Some(("other", 71u64)));
    let absent = event_binding_matches::<u64>("owner", None);
    assert(exact == Some(33) && other == None && absent == None); // checks event_binding_matches_rule with retained_binding_refuses_absence_and_other_binding in external_event_read_policy::retained_binding_refuses_absence_and_other_binding
}

pub fn retained_key_has_precedence_and_returns_the_original_context() {
    proof { reveal_strlit("event"); reveal_strlit("other"); }
    let wrong_key = retained_event_context("event", Some("other"), Some(Some(43u64)));
    let absent_key = retained_event_context("event", None, Some(Some(17u64)));
    let read = retained_event_context::<u64>("event", Some("event"), None);
    let absent = retained_event_context::<u64>("event", Some("event"), Some(None));
    let exact = retained_event_context("event", Some("event"), Some(Some(23u64)));
    assert(wrong_key == EventContext::Corrupt && absent_key == EventContext::Corrupt && read == EventContext::ReadContext && absent == EventContext::Corrupt && exact == EventContext::Retain(23)); // checks retained_event_context_rule with retained_key_has_precedence_and_returns_the_original_context in external_event_read_policy::retained_key_has_precedence_and_returns_the_original_context
}


pub fn exact_store_record_or_not_found() {
    let found = retained_event_record(Some(41u64));
    let missing = retained_event_record::<u64>(None);
    assert(found == Ok(41) && missing == Err(())); // checks retained_event_record_rule with exact_store_record_or_not_found in external_event_read_policy::exact_store_record_or_not_found
}

}
