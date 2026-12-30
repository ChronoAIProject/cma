//! Canonical kind and key of each legacy evidence record.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("key_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeySource<Text> {
    Turn(u64),
    Message(u64),
    Queued(u64),
    Approval(Text),
    Operation(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeyValue<Text> {
    Sequence(u64),
    Text(Text),
}

// Rule — Select the canonical BSON kind and the original coordinate that forms its key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_evidence_key_projection_rule(source, result)))]
pub fn project<Text>(source: KeySource<Text>) -> (&'static str, KeyValue<Text>) {
    match source {
        KeySource::Turn(turn) => ("turn", KeyValue::Sequence(turn)),
        KeySource::Message(sequence) => ("message", KeyValue::Sequence(sequence)),
        KeySource::Queued(sequence) => ("queued", KeyValue::Sequence(sequence)),
        KeySource::Approval(id) => ("approval", KeyValue::Text(id)),
        KeySource::Operation(origin) => ("operation", KeyValue::Sequence(origin)),
    }
}

// Rule — Require both stored strings to match the canonical kind and rendered key.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_evidence_key_match_rule(stored, expected, allowed)))]
pub fn agrees(stored: (&str, &str), expected: (&str, &str)) -> bool {
    stored.0 == expected.0 && stored.1 == expected.1
}
