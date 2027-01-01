//! Retained Agent log fields, custody checks and digest inputs.

use crate::rules::SegmentEnd;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("codec_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SEAL_BYTES: usize = 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures head_integer_fields_rule(fields)))]
pub fn head_integer_fields() -> [&'static str; 11] {
    [
        "format_version",
        "revision",
        "active_ordinal",
        "active_start_seq",
        "last_seq",
        "active_count",
        "active_bytes",
        "lifetime_count",
        "lifetime_bytes",
        "projection_format",
        "projection_through",
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures seal_integer_fields_rule(fields)))]
pub fn seal_integer_fields() -> [&'static str; 8] {
    [
        "format_version",
        "ordinal",
        "start_seq",
        "end_seq",
        "entry_count",
        "encoded_bytes",
        "prefix_count",
        "prefix_bytes",
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures exact_integer_fields_rule(values, valid)))]
pub fn exact_integer_fields(values: &[Option<i64>]) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |prior: int| 0 <= prior < index ==> (#[trigger] values@[prior]) is Some,
    ))]
    for index in 0..values.len() {
        if values[index].is_none() {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures seal_encoded_size_rule(bytes, fits)))]
pub fn seal_encoded_size_fits(bytes: usize) -> bool {
    bytes < MAX_SEAL_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires forall |actual: &'a T, previous: &'a T| #[trigger] equal.requires((actual, previous)),
        seal_comparison_answers_once(observed, expected, equal),
    ensures seal_predecessor_matches_rule(observed, expected, equal, matches),
))]
pub fn seal_predecessor_matches<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observed: Option<&'a T>,
    expected: &'a T,
    equal: F,
) -> bool {
    match observed {
        Some(actual) => equal(actual, expected),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures stored_segment_end_rule(agent, incarnation, ordinal, sequence, bytes, end)))]
pub fn stored_segment_end<'a>(
    agent: &'a str,
    incarnation: &'a str,
    ordinal: i64,
    sequence: i64,
    bytes: i64,
) -> SegmentEnd<'a> {
    SegmentEnd {
        agent,
        incarnation,
        ordinal,
        last_sequence: sequence,
        prefix_bytes: bytes,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentVersion {
    Int32(i32),
    Int64(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(version => ensures stored_agent_version_rule(stored, version)))]
pub fn stored_agent_version(stored: AgentVersion) -> Option<i64> {
    match stored {
        AgentVersion::Int32(version) => Some(version as i64),
        AgentVersion::Int64(version) => Some(version),
        AgentVersion::Other => None,
    }
}

// BSON 1.1 reserves subtype 0 for Generic binary data.
// https://bsonspec.org/spec.html
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures generic_binary_parts_rule(bytes, parts)))]
pub fn generic_binary_parts<T>(bytes: T) -> (u8, T) {
    (0, bytes)
}

#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures framed_digest_bytes_rule(bytes, field)))]
pub fn framed_digest_bytes(bytes: &[u8]) -> (u64, &[u8]) {
    (bytes.len() as u64, bytes)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DigestPart<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
    Signed(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures leaf_digest_input_rule(agent, incarnation, seq, raw, plan)))]
pub fn leaf_digest_input<'a>(
    agent: &'a str,
    incarnation: &'a str,
    seq: i64,
    raw: &'a [u8],
) -> (&'static str, [DigestPart<'a>; 4]) {
    (
        "cma.agent-log.leaf.sha256_raw_bson_v1\0",
        [
            DigestPart::Text(agent),
            DigestPart::Text(incarnation),
            DigestPart::Signed(seq),
            DigestPart::Bytes(raw),
        ],
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures incarnation_digest_input_rule(id, creation_key, created_at, plan)))]
pub fn incarnation_digest_input<'a>(
    id: &'a str,
    creation_key: &'a str,
    created_at: &'a str,
) -> (&'static str, [DigestPart<'a>; 3]) {
    (
        "cma.agent-log.incarnation.v1\0",
        [
            DigestPart::Text(id),
            DigestPart::Text(creation_key),
            DigestPart::Text(created_at),
        ],
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SealDigestInput<'a> {
    pub id: &'a str,
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub format: i64,
    pub ordinal: i64,
    pub first: i64,
    pub last: i64,
    pub entries: i64,
    pub bytes: i64,
    pub prefix_count: i64,
    pub prefix_bytes: i64,
    pub previous: Option<&'a [u8]>,
    pub leaves: &'a [u8],
    pub digest_version: &'a str,
    pub operation: &'a str,
    pub source_format: &'a str,
    pub storage_kind: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures seal_digest_input_rule(input, plan)))]
pub fn seal_digest_input(input: SealDigestInput<'_>) -> (&'static str, [DigestPart<'_>; 17]) {
    let previous = match input.previous {
        Some(previous) => previous,
        None => &[],
    };
    (
        "cma.agent-log.seal.sha256_raw_bson_v1\0",
        [
            DigestPart::Text(input.id),
            DigestPart::Text(input.agent),
            DigestPart::Text(input.incarnation),
            DigestPart::Signed(input.format),
            DigestPart::Signed(input.ordinal),
            DigestPart::Signed(input.first),
            DigestPart::Signed(input.last),
            DigestPart::Signed(input.entries),
            DigestPart::Signed(input.bytes),
            DigestPart::Signed(input.prefix_count),
            DigestPart::Signed(input.prefix_bytes),
            DigestPart::Bytes(previous),
            DigestPart::Bytes(input.leaves),
            DigestPart::Text(input.digest_version),
            DigestPart::Text(input.operation),
            DigestPart::Text(input.source_format),
            DigestPart::Text(input.storage_kind),
        ],
    )
}
