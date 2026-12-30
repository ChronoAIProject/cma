use cma_gateway::bot_context::*;
use vstd::prelude::*;

verus! {

pub fn check_context_expiration(seconds: i64) {
    let actual = expiration_milliseconds(seconds);
    let millis = expiration_milliseconds(2);
    let rejected = expiration_milliseconds(i64::MAX);
    let ghost value = seconds as int * 1000;
    let ghost exact = match actual {
        Some(value_ms) => value_ms as int == value,
        None => value > i64::MAX as int || value < i64::MIN as int,
    };
    assert(exact && millis == Some(2000_i64) && rejected is None); // checks context_expiration_rule with bot_context_cases::check_context_expiration in bot_setup::bot_context_expiry_requires_exact_future_milliseconds
}

pub fn check_context_future(expiry: i64, now: i64) {
    let actual = context_is_future(expiry, now);
    let future = context_is_future(2000, 1999);
    let equal = context_is_future(2000, 2000);
    assert((actual == (expiry > now)) && future && !equal); // checks context_future_rule with bot_context_cases::check_context_future in bot_setup::bot_context_expiry_requires_exact_future_milliseconds
}

pub fn check_context_header(schema: i64, expected_schema: i64, id: &str, expected_id: &str) {
    let actual = context_header_matches(schema, expected_schema, id, expected_id);
    let correct = context_header_matches(1, 1, "first", "first");
    let wrong_id = context_header_matches(1, 1, "first", "second");
    let wrong_schema = context_header_matches(2, 1, "first", "first");
    assert((actual == (schema == expected_schema && id@ == expected_id@)) && correct && !wrong_id && !wrong_schema); // checks context_header_rule with bot_context_cases::check_context_header in bot_setup::bot_context_store_pins_ttl_schema_and_identity
}

pub fn check_context_payload(
    expiry: Option<i64>, expected_expiry: i64,
    conversation: Option<&str>, expected_conversation: &str,
    event: Option<&str>, expected_event: &str,
) {
    let actual = context_payload_matches(expiry, expected_expiry, conversation, expected_conversation, event, expected_event);
    let exact = context_payload_matches(Some(2000), 2000, Some("chat"), "chat", Some("event"), "event");
    let wrong_clock = context_payload_matches(Some(2001), 2000, Some("chat"), "chat", Some("event"), "event");
    let wrong_conversation = context_payload_matches(Some(2000), 2000, Some("other"), "chat", Some("event"), "event");
    let missing_event = context_payload_matches(Some(2000), 2000, Some("chat"), "chat", None, "event");
    let ghost conversation_matches = match conversation { Some(value) => value@ == expected_conversation@, None => false };
    let ghost event_matches = match event { Some(value) => value@ == expected_event@, None => false };
    assert((actual == (expiry == Some(expected_expiry) && conversation_matches && event_matches)) && exact && !wrong_clock && !wrong_conversation && !missing_event); // checks context_payload_rule with bot_context_cases::check_context_payload in bot_setup::bot_context_payload_requires_exact_retained_evidence
}

pub fn check_context_redelivery(channel: bool, conversation: bool, activity: bool) {
    let actual = retained_fields_match(channel, conversation, activity);
    let valid = retained_fields_match(true, true, true);
    let wrong_channel = retained_fields_match(false, true, true);
    let wrong_conversation = retained_fields_match(true, false, true);
    let wrong_activity = retained_fields_match(true, true, false);
    assert((actual == (channel && conversation && activity)) && valid && !wrong_channel && !wrong_conversation && !wrong_activity); // checks context_redelivery_rule with bot_context_cases::check_context_redelivery in bot_setup::bot_context_redelivery_preserves_immutable_fields
}

pub fn check_context_insert_action(inserted: Result<(), bool>) {
    let actual = context_insert_action(inserted);
    let succeeded = context_insert_action(Ok(()));
    let duplicate = context_insert_action(Err(true));
    let failed = context_insert_action(Err(false));
    assert((match inserted {
        Ok(()) => actual is Retained,
        Err(duplicate) => if duplicate { actual is ReadExisting } else { actual is Unavailable },
    }) && succeeded is Retained && duplicate is ReadExisting && failed is Unavailable); // checks context_insert_action_rule with bot_context_cases::check_context_insert_action in bot_setup::bot_context_redelivery_preserves_immutable_fields
}

pub fn check_context_duplicate_readback(retained: Option<bool>) {
    let actual = context_duplicate_readback(retained);
    let exact = context_duplicate_readback(Some(true));
    let changed = context_duplicate_readback(Some(false));
    let missing = context_duplicate_readback(None);
    assert(actual == (retained == Some(true)) && exact && !changed && !missing); // checks context_duplicate_readback_rule with bot_context_cases::check_context_duplicate_readback in bot_setup::bot_context_redelivery_preserves_immutable_fields
}

pub fn check_context_lookup(id: &str, now: i64) {
    let actual = context_lookup(id, now);
    let live = context_lookup("a-context", 1700);
    let other = context_lookup("other-context", 0);
    assert(actual.identity_field@ == "_id"@ && actual.id@ == id@
        && actual.expiry_field@ == "expires_at"@ && actual.expiry_operator@ == "$gt"@
        && actual.observed_millis == now && live.id@ == "a-context"@ && live.observed_millis == 1700
        && other.id@ != live.id@ && other.observed_millis == 0); // checks context_lookup_rule with bot_context_cases::check_context_lookup in bot_setup::bot_context_store_pins_ttl_schema_and_identity
}

pub fn check_context_key_input(binding: &str, conversation: &str, event: &str) {
    let (b, c, e) = context_key_input(binding, conversation, event);
    let exact = context_key_input("binding", "chat", "message");
    let swapped = context_key_input("chat", "binding", "message");
    assert(b@ == binding@ && c@ == conversation@ && e@ == event@
        && exact.0@ == "binding"@ && exact.1@ == "chat"@ && exact.2@ == "message"@
        && exact.0@ != swapped.0@ && exact.1@ != swapped.1@); // checks context_key_input_rule with bot_context_cases::check_context_key_input in bot_setup::bot_context_store_pins_ttl_schema_and_identity
}

}
