//! Retention checks for verified Bot setup events.
use super::audit::field_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bot_context_spec.rs");

// Rule — Convert an expiry in seconds to the exact BSON millisecond value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_expiration_rule(seconds, result)))]
pub fn expiration_milliseconds(seconds: i64) -> Option<i64> {
    seconds.checked_mul(1000)
}

// Rule — A retained expiry must be strictly later than the observed clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_future_rule(expiry, now, result)))]
pub fn context_is_future(expiry: i64, now: i64) -> bool {
    expiry > now
}

// Rule — The retained record has the requested identity in the configured schema.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_header_rule(schema, expected_schema, id, expected_id, result)))]
pub fn context_header_matches(
    schema: i64,
    expected_schema: i64,
    id: &str,
    expected_id: &str,
) -> bool {
    schema == expected_schema && field_matches(Some(id), Some(expected_id))
}

// Rule — Payload expiry and both nested identities must all match the retained event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_payload_rule(expiry, expected_expiry, conversation, expected_conversation, event, expected_event, result)))]
pub fn context_payload_matches(
    expiry: Option<i64>,
    expected_expiry: i64,
    conversation: Option<&str>,
    expected_conversation: &str,
    event: Option<&str>,
    expected_event: &str,
) -> bool {
    expiry == Some(expected_expiry)
        && field_matches(conversation, Some(expected_conversation))
        && field_matches(event, Some(expected_event))
}

// Rule — Redelivery must preserve all three immutable JSON fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_redelivery_rule(channel, conversation, activity, result)))]
pub fn retained_fields_match(channel: bool, conversation: bool, activity: bool) -> bool {
    channel && conversation && activity
}
