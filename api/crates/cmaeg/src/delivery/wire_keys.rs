//! Deterministic outbound wire identifiers derived from runtime operation identity.
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WireIdentity {
    pub operation: String,
    pub event_time: Option<i64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WireContext<'a> {
    pub operation: &'a str,
    pub event_time: Option<i64>,
}
impl WireIdentity {
    pub fn new(operation: String, event_time: Option<i64>) -> Self {
        Self {
            operation,
            event_time,
        }
    }
    pub fn as_ref(&self) -> WireContext<'_> {
        WireContext {
            operation: &self.operation,
            event_time: self.event_time,
        }
    }
}
fn digest(tuple: &impl serde::Serialize) -> sha2::digest::Output<Sha256> {
    Sha256::digest(serde_json::to_vec(tuple).expect("wire-key tuple serializes"))
}
fn format_uuid(hash: &[u8]) -> String {
    let mut b: [u8; 16] = hash[..16].try_into().unwrap();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(b).to_string()
}
pub(crate) fn discord_nonce(operation: &str, part: u32) -> String {
    let mut hex = format!("{:x}", digest(&("cmaeg-discord-nonce-v1", operation, part)));
    hex.truncate(25);
    hex
}
pub(crate) fn lark_uuid(operation: &str, part: u32) -> String {
    format_uuid(&digest(&("cmaeg-lark-uuid-v1", operation, part)))
}
pub(crate) fn custom_webhook_id(op: &str, url: &str, ordinal: u32) -> String {
    format_uuid(&digest(&("cmaeg-custom-webhook-v1", op, url, ordinal)))
}
pub(crate) fn relay_idempotency_key(operation: &str, part: u32) -> String {
    format!(
        "{:x}",
        digest(&("cmaeg-relay-idempotency-v1", operation, part))
    )
}
pub(crate) fn format_rfc3339_utc(unix_secs: i64) -> Option<String> {
    let dt = time::OffsetDateTime::from_unix_timestamp(unix_secs).ok()?;
    dt.format(&time::format_description::well_known::Rfc3339)
        .ok()
}
pub(crate) fn keyed_time(wire: WireContext<'_>) -> Result<(&str, String), &'static str> {
    let ts = wire.event_time.ok_or("webhook_event_time_missing")?;
    Ok((
        wire.operation,
        format_rfc3339_utc(ts).ok_or("webhook_event_time_invalid")?,
    ))
}
#[cfg(test)]
#[path = "wire_keys_tests.rs"]
mod tests;
