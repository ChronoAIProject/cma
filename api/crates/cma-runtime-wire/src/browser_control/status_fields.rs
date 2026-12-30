use super::{
    command_fields, BrowserControlAudit, BrowserControlRequest, BrowserControlState,
    BrowserControlStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_fields_spec.rs");

// Rule — The actor and client selectors, command fields and supplied input must all be admissible.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == control_request_rule(request)))]
pub fn request_fields_valid(request: &BrowserControlRequest) -> bool {
    command_fields::valid_identifier(&request.actor, 128)
        && command_fields::valid_identifier(&request.client_id, 64)
        && command_fields::allowed(
            request.command,
            request.context_id.is_some(),
            request.operation_id.is_some(),
            request.expected_revision.is_some(),
            request.lease_token.is_some(),
            request.input.is_some(),
        )
        && match &request.input {
            Some(input) => input.valid(),
            None => true,
        }
}

// Rule — Bound optional text by its byte length.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == optional_control_text_rule(value, maximum)))]
pub fn optional_control_text(value: Option<&str>, maximum: usize) -> bool {
    match value {
        Some(text) => text.as_bytes().len() <= maximum,
        None => true,
    }
}

// Rule — Admit exactly the six audit event names and bounded event text within the current revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == control_audit_rule(event, revision)))]
pub fn audit_event_valid(event: &BrowserControlAudit, revision: u64) -> bool {
    let kind = event.kind.as_str();
    event.revision <= revision
        && (kind == "acquired"
            || kind == "input"
            || kind == "returned"
            || kind == "renewed"
            || kind == "expired"
            || kind == "unknown")
        && event.actor.as_str().as_bytes().len() <= 128
        && event.client_id.as_str().as_bytes().len() <= 64
        && event.at.as_str().as_bytes().len() <= 32
}

// Rule — Validate lease metadata and every strictly increasing audit entry within the limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == control_status_rule(status)))]
pub fn status_fields_valid(status: &BrowserControlStatus) -> bool {
    let client = match &status.client_id {
        Some(text) => Some(text.as_str()),
        None => None,
    };
    let expires = match &status.expires_at {
        Some(text) => Some(text.as_str()),
        None => None,
    };
    if status.lease_duration_ms != 15000
        || status.audit.len() > 128
        || !optional_control_text(client, 64)
        || !optional_control_text(expires, 32)
        || (matches!(status.state, BrowserControlState::User)
            && (client.is_none() || expires.is_none()))
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> control_audit_rule(#[trigger] &status.audit@[i], status.revision),
            forall |i: int| 1 <= i < index ==> (#[trigger] status.audit@[i]).revision > status.audit@[i-1].revision,
    ))]
    for index in 0..status.audit.len() {
        let event = &status.audit[index];
        if !audit_event_valid(event, status.revision)
            || (index > 0 && status.audit[index - 1].revision >= event.revision)
        {
            return false;
        }
    }
    true
}
