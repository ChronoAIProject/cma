//! Encode the original legacy ACP conversation frame.
use serde_json::Value;

use super::acp_write_policy::{legacy_acp_frame_capacity, LANE_CONVERSATION};

#[derive(Debug, PartialEq, Eq)]
pub enum FrameEncodingRefusal {
    Encoding,
    TooLarge,
}

// formal: blocked — Serialize the original JSON and prepend its ACP conversation lane. | serde_json encoding and Vec allocation | Use the actual length and checked frame capacity before allocating the prefixed payload. | hosted_acp_write::legacy_acp_write_keeps_exact_lane_payload_and_limit
pub fn encode_legacy_acp_frame(frame: &Value) -> Result<Vec<u8>, FrameEncodingRefusal> {
    let body = serde_json::to_vec(frame).map_err(|_| FrameEncodingRefusal::Encoding)?;
    let capacity = legacy_acp_frame_capacity(body.len()).ok_or(FrameEncodingRefusal::TooLarge)?;
    let mut framed = Vec::with_capacity(capacity);
    framed.push(LANE_CONVERSATION);
    framed.extend_from_slice(&body);
    Ok(framed)
}
