use crate::{
    prompt_identity::PromptIdentity, runtime::RuntimeHandle, AgentSlot, RuntimeOutputSource,
};
use serde::{Deserialize, Serialize};
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SEAL_VERSION: u32 = 1;
/// A disjoint version prevents any older consumer from interpreting a refusal
/// to accept input as proof of execution.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const UNWRITTEN_VERSION: u32 = 2;
pub const MAX_SEAL_BYTES: usize = 4_096;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stale_turn_image_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("stale_turn_evidence_exports_spec.rs");

/// Keep a single released digest valid when adding qualified runtime variants.
// Rule — Require every comma-delimited component to be a lexical image digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == valid_image_digests_rule(images.spec_bytes())))]
pub fn valid_image_digests(images: &str) -> bool {
    !image_digest::contains_image_field(images.as_bytes(), image_digest::FieldMatch::Invalid)
}

// Rule — Match one comma-delimited field against the suffix after the last at-sign, or the full observation without an at-sign.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == image_qualification_rule(images.spec_bytes(), observed.spec_bytes())))]
pub fn image_is_qualified(images: &str, observed: &str) -> bool {
    let bytes = observed.as_bytes();
    let start = image_digest::digest_suffix_start(bytes);
    image_digest::contains_image_field(
        images.as_bytes(),
        image_digest::FieldMatch::Exact(&bytes[start..]),
    )
}
pub(crate) use image_digest::same_bytes as relay_bytes_equal;

mod image_digest {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;
    #[cfg(verus_keep_ghost)]
    include!("stale_turn_image_spec.rs");

    // Rule — Require the sha256 prefix and exactly 64 lowercase ASCII hexadecimal bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures result == image_digest_entry_rule(bytes@),
    ))]
    pub fn digest_entry(bytes: &[u8]) -> bool {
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
            invariant bytes.len() == 71,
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

    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub enum FieldMatch<'a> {
        Invalid,
        Exact(&'a [u8]),
    }

    // Rule — Identify a malformed digest or an exact byte match according to the selected check.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == image_field_matches(bytes@, check)))]
    pub fn field_matches(bytes: &[u8], check: &FieldMatch<'_>) -> bool {
        match check {
            FieldMatch::Invalid => !digest_entry(bytes),
            FieldMatch::Exact(digest) => same_bytes(bytes, digest),
        }
    }

    // Rule — Require the same length and byte at every position.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == image_bytes_equal(left@, right@)))]
    pub fn same_bytes(left: &[u8], right: &[u8]) -> bool {
        if left.len() != right.len() {
            return false;
        }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant left.len() == right.len(),
                forall |i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        ))]
        for index in 0..left.len() {
            if left[index] != right[index] {
                return false;
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(left@ =~= right@); }
        true
    }

    // Rule — Test every whole comma-delimited field, including empty fields.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == contains_image_field_rule(bytes@, &check)))]
    pub fn contains_image_field(bytes: &[u8], check: FieldMatch<'_>) -> bool {
        let mut start = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant start <= index <= bytes@.len(),
                start == 0 || bytes@[start - 1] == b',',
                forall |i: int| start <= i < index ==> #[trigger] bytes@[i] != b',',
                forall |lo: int, hi: int| hi < index && #[trigger] image_field(bytes@, lo, hi)
                    ==> !image_field_matches(bytes@.subrange(lo, hi), &check),
        ))]
        for index in 0..bytes.len() {
            if bytes[index] == b',' {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(image_field(bytes@, start as int, index as int)); }
                if field_matches(&bytes[start..index], &check) {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! { assert(contains_image_field_rule(bytes@, &check)); }
                    return true;
                }
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert forall |lo: int| #[trigger] image_field(bytes@, lo, index as int)
                        implies lo == start by {
                        assert(image_field(bytes@, start as int, index as int));
                        if lo < start {
                            assert(bytes@[start - 1] != b',');
                        } else if start < lo {
                            assert(bytes@[lo - 1] != b',');
                        }
                    }
                }
                start = index + 1;
            }
        }
        let end = bytes.len();
        let found = field_matches(&bytes[start..end], &check);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(image_field(bytes@, start as int, end as int));
            assert forall |lo: int| #[trigger] image_field(bytes@, lo, end as int)
                implies lo == start by {
                assert(image_field(bytes@, start as int, end as int));
                if lo < start {
                    assert(bytes@[start - 1] != b',');
                } else if start < lo {
                    assert(bytes@[lo - 1] != b',');
                }
            }
            assert(found ==> contains_image_field_rule(bytes@, &check));
            assert(!found ==> !contains_image_field_rule(bytes@, &check));
        }
        found
    }

    // Rule — Locate the start of the suffix after the last at-sign.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_digest_suffix_start(bytes@, result as int)))]
    pub fn digest_suffix_start(bytes: &[u8]) -> usize {
        let mut start = bytes.len();
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant start <= bytes@.len(),
                forall |i: int| start <= i < bytes@.len() ==> #[trigger] bytes@[i] != b'@',
            decreases start,
        ))]
        while start > 0 {
            if bytes[start - 1] == b'@' {
                return start;
            }
            start -= 1;
        }
        0
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SealedOutput {
    Empty { stream_id: String },
    Through { source: RuntimeOutputSource },
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "SealedOutput",
    rename = "SealedOutput",
    tag = "position",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum SealedOutputWire {
    Empty { stream_id: String },
    Through { source: RuntimeOutputSource },
}

impl Serialize for SealedOutput {
    // formal: blocked — Emit the existing position tag and payload. | Serde | The remote derive owns the variant encoding. | stale_turn_evidence::sealed_output_keeps_exact_serde_shape
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SealedOutputWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for SealedOutput {
    // formal: blocked — Decode the existing position tag and payload. | Serde | The remote derive owns the variant decoder. | stale_turn_evidence::sealed_output_keeps_exact_serde_shape
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        SealedOutputWire::deserialize(deserializer)
    }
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "StaleTurnTarget",
    rename = "StaleTurnTarget",
    deny_unknown_fields
)]
struct StaleTurnTargetWire {
    sandbox_id: String,
    slot: AgentSlot,
    runtime: RuntimeHandle,
    runtime_boot: String,
    runtime_generation: u64,
    conversation_id: String,
    conversation_generation: u64,
    command_id: String,
    operation_sequence: u64,
    turn_sequence: u64,
    writer_epoch: u64,
    stream_id: Option<String>,
}

impl Serialize for StaleTurnTarget {
    // formal: blocked — Emit the original target record. | Serde | The remote derive owns the field encoding. | recovery::stale_turn_stop_uses_the_opaque_runtime_address
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StaleTurnTargetWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for StaleTurnTarget {
    // formal: blocked — Decode the original target record. | Serde | The remote derive owns the field decoder. | recovery::stale_turn_stop_uses_the_opaque_runtime_address
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        StaleTurnTargetWire::deserialize(deserializer)
    }
}

impl StaleTurnTarget {
    // formal: blocked — Derive the prompt identity from this conversation, generation and turn. | SHA-256 | PromptIdentity::new hashes the three projected coordinates through the SHA-256 library. | stale_turn_evidence::durable_output_requires_exact_presence_and_fields
    pub fn prompt(&self) -> PromptIdentity {
        PromptIdentity::new(
            &self.conversation_id,
            self.conversation_generation,
            self.turn_sequence,
        )
    }

    // formal: core — Check the entire retained target using the UUID library for its stream. | UUID parser | The UUID parser supplies the stream observation to the checked target rule. | stale_turn_match_rules::target_allowed_with
    pub fn is_valid(&self) -> bool {
        crate::stale_turn_match_rules::target_allowed_with(self, parse_uuid)
    }
}

/// A producer has either stopped this exact accepted prompt or permanently
/// refused it before admission. Both claims bind a final output position.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct StaleTurnSeal {
    pub version: u32,
    pub target: StaleTurnTarget,
    pub prompt_id: String,
    pub stop_receipt_id: String,
    pub output: SealedOutput,
}

impl StaleTurnSeal {
    // formal: core — Require the admitted stop key and sealed producer evidence. | UUID and SHA-256 | The UUID parser and prompt hash supply observations to the checked admitted-stop rule. | stale_turn_match_rules::admitted_stop_matches
    pub fn matches_admitted_stop(&self, expected: &StaleTurnTarget, stop_key: &str) -> bool {
        crate::stale_turn_match_rules::admitted_stop_matches(
            self,
            expected,
            stop_key,
            parse_uuid,
            |conversation, generation, turn| PromptIdentity::new(conversation, generation, turn),
        )
    }

    // formal: core — Require the sealed producer evidence. | UUID and SHA-256 | The UUID parser and prompt hash supply observations to the checked sealed-output rule. | stale_turn_match_rules::sealed_matches
    pub fn matches(&self, expected: &StaleTurnTarget) -> bool {
        crate::stale_turn_match_rules::sealed_matches(
            self,
            expected,
            parse_uuid,
            |conversation, generation, turn| PromptIdentity::new(conversation, generation, turn),
        )
    }

    // formal: core — Require unwritten producer evidence and an identified stream. | UUID and SHA-256 | The UUID parser and prompt hash supply observations to the checked unwritten-output rule. | stale_turn_match_rules::unwritten_matches
    pub fn matches_unwritten(&self, expected: &StaleTurnTarget) -> bool {
        crate::stale_turn_match_rules::unwritten_matches(
            self,
            expected,
            parse_uuid,
            |conversation, generation, turn| PromptIdentity::new(conversation, generation, turn),
        )
    }

    // formal: core — Compare the actual sealed output against the actual durable observation. | stale_turn_evidence_rules::durable_output_agrees
    pub fn matches_durable_output(&self, durable: Option<&RuntimeOutputSource>) -> bool {
        crate::stale_turn_evidence_rules::durable_output_agrees(&self.output, durable)
    }
}

// formal: blocked — Parse a UUID observation. | UUID | The exact text width and success checks are proved in stale_turn_match_rules::target_allowed_with and stale_turn_match_rules::matches_target. | stale_turn_evidence::stale_turn_stream_and_boot_keep_exact_wire_grammar
fn parse_uuid(value: &String) -> bool {
    uuid::Uuid::parse_str(value).is_ok()
}
