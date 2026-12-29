use crate::rules::{deletion_disposition, target_id, DeleteDisposition};
use layer2_core::bots::BotError;
use reqwest::Response;

// formal: blocked — Combine the validated channel identifier with a strictly positive expected version. | public_gateway_identifiers_keep_distinct_wire_rules
pub fn valid_channel(channel: &str, version: u64) -> bool {
    valid_id(channel, 512) && version > 0
}

// formal: core — Observe textual length, padding, dot segments and control characters before applying the identifier rule. | rules::target_id
pub fn valid_id(value: &str, maximum: usize) -> bool {
    target_id(
        value.len(),
        maximum,
        value.trim() == value,
        matches!(value, "." | ".."),
        value.chars().any(char::is_control),
    )
}

// formal: blocked — Read the exact protocol version header from reqwest without accepting absent metadata. | gateway_delete_preserves_protocol_and_status_precedence
pub fn gateway_protocol(response: &Response) -> bool {
    response
        .headers()
        .get("cmaeg-protocol-version")
        .is_some_and(|value| value == "1")
}

// formal: core — Pass the response status and protocol marker, then return the selected Bot error. | rules::deletion_disposition
pub fn interactive_delete(response: &Response) -> Result<(), BotError> {
    match deletion_disposition(response.status().as_u16(), gateway_protocol(response)) {
        DeleteDisposition::Deleted => Ok(()),
        DeleteDisposition::Forbidden => Err(BotError::Forbidden),
        DeleteDisposition::Conflict => Err(BotError::Conflict),
        DeleteDisposition::Unavailable => Err(BotError::Unavailable),
    }
}
