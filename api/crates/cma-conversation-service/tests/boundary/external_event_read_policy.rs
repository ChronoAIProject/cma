use cma_conversation_service::external_event_read_policy::*;

#[test]
fn retained_binding_refuses_absence_and_other_binding() {
    assert_eq!(event_binding_matches("owner", Some(("owner", 33u64))), Some(33));
    assert_eq!(event_binding_matches("owner", Some(("other", 71u64))), None);
    assert_eq!(event_binding_matches::<u64>("owner", None), None);
}

#[test]
fn retained_key_has_precedence_and_returns_the_original_context() {
    let context = String::from("fixture payload");
    assert_eq!(retained_event_context("event", Some("other"), Some(Some(&context))), EventContext::Corrupt);
    assert_eq!(retained_event_context("event", None, Some(Some(&context))), EventContext::Corrupt);
    assert_eq!(retained_event_context::<&String>("event", Some("event"), None), EventContext::ReadContext);
    assert_eq!(retained_event_context::<&String>("event", Some("event"), Some(None)), EventContext::Corrupt);
    let EventContext::Retain(selected) = retained_event_context("event", Some("event"), Some(Some(&context))) else {
        panic!("expected original context");
    };
    assert!(std::ptr::eq(selected, &context));
}

#[test]
fn exact_store_record_or_not_found() {
    assert_eq!(retained_event_record(Some(String::from("original"))), Ok(String::from("original")));
    assert_eq!(retained_event_record::<String>(None), Err(()));
}
