verus! {

pub open spec fn context_expiration_rule(seconds: i64, result: Option<i64>) -> bool {
    let millis = seconds as int * 1000;
    match result {
        Some(expiry) => expiry as int == millis,
        None => millis < i64::MIN as int || millis > i64::MAX as int,
    }
}

pub open spec fn context_future_rule(expiry: i64, now: i64, result: bool) -> bool {
    !result <==> expiry <= now
}

pub open spec fn context_header_rule(
    schema: i64, expected_schema: i64, id: &str, expected_id: &str, result: bool,
) -> bool {
    result <==> (schema == expected_schema && id@ == expected_id@)
}

pub open spec fn context_payload_rule(
    expiry: Option<i64>, expected_expiry: i64,
    conversation: Option<&str>, expected_conversation: &str,
    event: Option<&str>, expected_event: &str, result: bool,
) -> bool {
    result <==> (expiry == Some(expected_expiry)
        && super::audit::field_text(conversation) == Some(expected_conversation@)
        && super::audit::field_text(event) == Some(expected_event@))
}

pub open spec fn context_redelivery_rule(
    channel: bool, conversation: bool, activity: bool, result: bool,
) -> bool {
    !result <==> (!channel || !conversation || !activity)
}

pub open spec fn context_insert_action_rule(
    inserted: Result<(), bool>, result: ContextInsertAction,
) -> bool {
    ((result is ReadExisting) <==> inserted == Err(true))
        && ((result is Retained) <==> inserted is Ok)
}

pub open spec fn context_duplicate_readback_rule(immutable_match: Option<bool>, result: bool) -> bool {
    result <==> immutable_match == Some(true)
}

pub open spec fn context_lookup_rule(id: &str, observed_millis: i64, result: LiveContextLookup) -> bool {
    (result.identity_field@, result.id@) == ("_id"@, id@)
        && (result.expiry_field@, result.expiry_operator@, result.observed_millis)
            == ("expires_at"@, "$gt"@, observed_millis)
}

pub open spec fn context_key_input_rule(
    binding: &str, conversation: &str, event: &str, result: (&str, &str, &str),
) -> bool {
    (result.0@, result.1@, result.2@) == (binding@, conversation@, event@)
}

}
