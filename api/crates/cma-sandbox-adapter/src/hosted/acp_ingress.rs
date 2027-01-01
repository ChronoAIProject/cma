//! Observe and size the original ACP ingress before reserving concrete transport storage.
use super::acp_ingress_policy::{ingress_wire_size, ingress_prompt_id};
use super::acp_write_policy::MAX_FRAME_BYTES;
use serde_json::Value;

// formal: core — Apply the exact borrowed prompt-identity grammar without copying it. | hosted::acp_ingress_policy::ingress_prompt_id
pub fn valid_prompt_id(value: &str) -> bool {
    ingress_prompt_id(value)
}

// formal: blocked — Count the real serialized bytes before any frame allocation. | Serde JSON writer | Feed every actual write through the bounded cumulative length decision. | acp_ingress_policy::original_admitted_ingress_boundaries
pub fn wire_length(frame: &Value) -> serde_json::Result<usize> {
    let mut length = EncodedLength(0);
    serde_json::to_writer(&mut length,frame)?;
    Ok(length.0)
}

struct EncodedLength(usize);

impl std::io::Write for EncodedLength {
    // formal: core — Accumulate the original complete length within the actual wire limit. | hosted::acp_ingress_policy::ingress_wire_size
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = ingress_wire_size(self.0, bytes.len(), MAX_FRAME_BYTES)
            .ok_or_else(|| std::io::Error::other("conversation encoding exceeds its bound"))?;
        Ok(bytes.len())
    }

    // formal: no decision — The size-only writer has no buffer to flush.
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
