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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ContextInsertAction {
    Retained,
    ReadExisting,
    Unavailable,
}

/// A duplicate write is the only insert outcome that calls the readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_insert_action_rule(inserted, result)))]
pub fn context_insert_action(inserted: Result<(), bool>) -> ContextInsertAction {
    match inserted {
        Ok(()) => ContextInsertAction::Retained,
        Err(true) => ContextInsertAction::ReadExisting,
        Err(false) => ContextInsertAction::Unavailable,
    }
}

/// A duplicate write can succeed only if a live, identical event is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_duplicate_readback_rule(immutable_match, result)))]
pub fn context_duplicate_readback(immutable_match: Option<bool>) -> bool {
    matches!(immutable_match, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveContextLookup<'a> {
    pub identity_field: &'static str,
    pub id: &'a str,
    pub expiry_field: &'static str,
    pub expiry_operator: &'static str,
    pub observed_millis: i64,
}

/// Read the exact context ID only while its expiry is strictly after the observed clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_lookup_rule(id, observed_millis, result)))]
pub fn context_lookup(id: &str, observed_millis: i64) -> LiveContextLookup<'_> {
    LiveContextLookup {
        identity_field: "_id",
        id,
        expiry_field: "expires_at",
        expiry_operator: "$gt",
        observed_millis,
    }
}

/// Preserve the three ordered strings that Serde frames as a JSON array.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_key_input_rule(binding, conversation, event, result)))]
pub fn context_key_input<'a>(
    binding: &'a str,
    conversation: &'a str,
    event: &'a str,
) -> (&'a str, &'a str, &'a str) {
    (binding, conversation, event)
}
