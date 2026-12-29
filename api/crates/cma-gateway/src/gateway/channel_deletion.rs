use crate::rules::{
    deletion_disposition, target_id, transport::gateway_protocol_header, DeleteDisposition,
};
use layer2_core::bots::BotError;
use reqwest::Response;

// Proof open — Prove the conjunction of exact identifier validity and strictly positive version, including the adaptation from Rust string trimming and character classification.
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

// formal: core — Read the named reqwest header as bytes and apply the verified marker rule. | rules::transport::gateway_protocol_header
pub fn gateway_protocol(response: &Response) -> bool {
    gateway_protocol_header(
        response
            .headers()
            .get("cmaeg-protocol-version")
            .map(|value| value.as_bytes()),
    )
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
