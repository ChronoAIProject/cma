use crate::rules::{deletion_disposition, target_id, DeleteDisposition};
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

// Proof open — Prove exact matching of the named HTTP response header and its value through reqwest HeaderMap and HeaderValue.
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
