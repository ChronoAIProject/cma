use crate::{
    prompt_identity::PromptIdentity, runtime::RuntimeHandle, AgentSlot, RuntimeOutputSource,
};
use serde::{Deserialize, Serialize};
pub const SEAL_VERSION: u32 = 1;
/// A disjoint version prevents any older consumer from interpreting a refusal
/// to accept input as proof of execution.
pub const UNWRITTEN_VERSION: u32 = 2;
pub const MAX_SEAL_BYTES: usize = 4_096;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stale_turn_image_exports_spec.rs");

/// Keep a single released digest valid when adding qualified runtime variants.
// formal: blocked — Require every comma-delimited component to pass the exact lexical image rule. | library conversion | The entry validator is checked but the split and all-entry composition are unproved.
pub fn valid_image_digests(images: &str) -> bool {
    images.split(',').all(image_digest::digest_entry)
}

// formal: blocked — Compare the exact suffix after the last at-sign with every comma-delimited entry. | library conversion | Exact splitting and membership are unproved.
pub fn image_is_qualified(images: &str, observed: &str) -> bool {
    let digest = observed
        .rsplit_once('@')
        .map_or(observed, |(_, value)| value);
    images.split(',').any(|image| image == digest)
}
mod image_digest {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;
    #[cfg(verus_keep_ghost)]
    include!("stale_turn_image_spec.rs");

    // Rule — Require the sha256 prefix and exactly 64 lowercase ASCII hexadecimal bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures result == image_digest_entry_rule(entry.spec_bytes()),
    ))]
    pub fn digest_entry(entry: &str) -> bool {
        let bytes = entry.as_bytes();
        if bytes.len() != 71
            || bytes[0] != b's'
            || bytes[1] != b'h'
            || bytes[2] != b'a'
            || bytes[3] != b'2'
            || bytes[4] != b'5'
            || bytes[5] != b'6'
            || bytes[6] != b':'
        {
            return false;
        }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant bytes@ == entry.spec_bytes(), bytes.len() == 71,
                bytes@.take(7) =~= image_digest_prefix(),
                forall |i: int| 7 <= i < index ==> {
                    let byte = #[trigger] bytes@[i];
                    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
                },
        ))]
        for index in 7..bytes.len() {
            let byte = bytes[index];
            if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "position", rename_all = "snake_case", deny_unknown_fields)]
pub enum SealedOutput {
    Empty { stream_id: String },
    Through { source: RuntimeOutputSource },
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StaleTurnHold {
    #[error("the producer seal is unsupported")]
    Unsupported,
    #[error("the producer has not proved a final output boundary")]
    Unconfirmed,
    #[error("a canonical result is available through the existing recorder")]
    CanonicalResult,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaleTurnTarget {
    pub sandbox_id: String,
    pub slot: AgentSlot,
    pub runtime: RuntimeHandle,
    pub runtime_boot: String,
    pub runtime_generation: u64,
    pub conversation_id: String,
    pub conversation_generation: u64,
    pub command_id: String,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
    pub writer_epoch: u64,
    pub stream_id: Option<String>,
}

impl StaleTurnTarget {
    // formal: blocked — Derive the prompt identity from this conversation, generation and turn. | wire identity | Exact field wiring to prompt construction is unproved.
    pub fn prompt(&self) -> PromptIdentity {
        PromptIdentity::new(
            &self.conversation_id,
            self.conversation_generation,
            self.turn_sequence,
        )
    }

    // formal: blocked — Validate each retained target identity, sequence and optional output stream. | wire validation | Field composition and UUID conversion are unproved.
    pub fn is_valid(&self) -> bool {
        identifier(&self.sandbox_id, 256)
            && identifier(&self.slot.0, 256)
            && identifier(self.runtime.as_str(), 512)
            && hex(&self.runtime_boot, 32)
            && self.runtime_generation != 0
            && identifier(&self.conversation_id, 1024)
            && self.conversation_generation != 0
            && identifier(&self.command_id, 256)
            && self.operation_sequence != 0
            && self.turn_sequence != 0
            && self.writer_epoch != 0
            && self.stream_id.as_deref().is_none_or(valid_stream)
    }
}

/// A producer has either stopped this exact accepted prompt or permanently
/// refused it before admission. Both claims bind a final output position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaleTurnSeal {
    pub version: u32,
    pub target: StaleTurnTarget,
    pub prompt_id: String,
    pub stop_receipt_id: String,
    pub output: SealedOutput,
}

impl StaleTurnSeal {
    // formal: blocked — Require the admitted stop key and matching producer seal. | wire validation | Full evidence composition is unproved.
    pub fn matches_admitted_stop(&self, expected: &StaleTurnTarget, stop_key: &str) -> bool {
        self.stop_receipt_id == stop_key && self.matches(expected)
    }

    // formal: blocked — Require the producer seal version and matching target. | wire validation | Full evidence composition is unproved.
    pub fn matches(&self, expected: &StaleTurnTarget) -> bool {
        self.version == SEAL_VERSION && self.matches_target(expected)
    }

    // formal: blocked — Require the unwritten version and the exact identified target. | wire validation | Full evidence composition is unproved.
    pub fn matches_unwritten(&self, expected: &StaleTurnTarget) -> bool {
        self.version == UNWRITTEN_VERSION
            && expected.stream_id.is_some()
            && self.matches_target(expected)
    }

    // formal: blocked — Correlate the target, prompt, receipt and output evidence in order. | wire validation | Full evidence composition is unproved.
    fn matches_target(&self, expected: &StaleTurnTarget) -> bool {
        if &self.target != expected
            || !expected.is_valid()
            || self.prompt_id != expected.prompt().as_str()
            || !identifier(&self.stop_receipt_id, 256)
        {
            return false;
        }
        match &self.output {
            SealedOutput::Empty { stream_id } => {
                valid_stream(stream_id)
                    && expected
                        .stream_id
                        .as_ref()
                        .is_none_or(|stream| stream == stream_id)
            }
            SealedOutput::Through { source } => {
                valid_stream(&source.stream_id)
                    && expected
                        .stream_id
                        .as_ref()
                        .is_none_or(|stream| stream == &source.stream_id)
                    && source.native_conversation_id == expected.conversation_id
                    && (1..u64::MAX).contains(&source.cursor)
                    && hex(&source.payload_sha256, 64)
            }
        }
    }

    // formal: blocked — Require absence for an empty seal or exact durable evidence for a through seal. | wire validation | Full evidence composition is unproved.
    pub fn matches_durable_output(&self, durable: Option<&RuntimeOutputSource>) -> bool {
        match (&self.output, durable) {
            (SealedOutput::Empty { .. }, None) => true,
            (SealedOutput::Through { source }, Some(durable)) => source == durable,
            _ => false,
        }
    }
}

// formal: blocked — Require a parseable UUID of exactly 36 bytes. | library conversion | The parser outcome and byte check are unproved.
fn valid_stream(value: &str) -> bool {
    value.len() == 36 && uuid::Uuid::parse_str(value).is_ok()
}

// formal: core — Require the identifier byte bound and reject control scalars. | bounded_text::valid
fn identifier(value: &str, max: usize) -> bool {
    crate::bounded_text::valid(value, max, false)
}

// formal: blocked — Require exactly the specified number of ASCII hexadecimal bytes. | wire conversion | The case-insensitive byte grammar is unproved.
fn hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
