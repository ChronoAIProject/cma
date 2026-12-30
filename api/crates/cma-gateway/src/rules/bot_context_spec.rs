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

}
