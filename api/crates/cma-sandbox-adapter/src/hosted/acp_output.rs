//! Decode a retained envelope without exposing body bytes before admission.
use super::acp_evidence as rules;
pub const HEADER_BYTES: usize = 24;

#[derive(Debug, Clone, Copy)]
pub struct Position {
    stream: uuid::Uuid,
    cursor: u64,
}

impl Position {
    // formal: blocked — Decode the original 24-byte big-endian prefix before taking the output lock. | UUID and slice conversion | Admit a complete bounded frame without borrowing any retained bytes beyond it. | exact_retained_frame
    pub fn parse(bytes: &[u8], limit: usize) -> Option<Self> {
        if bytes.len() < HEADER_BYTES || bytes.len() - HEADER_BYTES > limit {
            return None;
        }
        Some(Self {
            stream: uuid::Uuid::from_slice(&bytes[..16]).ok()?,
            cursor: u64::from_be_bytes(bytes[16..24].try_into().ok()?),
        })
    }
    // formal: core — Feed the two UUID values and the original cursor directly to the continuity check. | acp_evidence::output_continuity
    pub fn accept(self, expected: uuid::Uuid, previous: Option<u64>) -> Option<(uuid::Uuid, u64)> {
        rules::output_continuity(
            expected.as_u128(),
            self.stream.as_u128(),
            previous,
            self.cursor,
        )
        .then_some((self.stream, self.cursor))
    }
}
