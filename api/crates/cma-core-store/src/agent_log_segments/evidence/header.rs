//! Exact lookup identity and indexed BSON shape of stored evidence.

use super::super::evidence_rules::evidence_position_is_valid;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("header_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SeekField {
    Absent,
    Int64,
    Other,
}

// Rule — Output changes have two signed seek fields. Other evidence omits both.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_evidence_wire_header_rule(kind, turn, ordinal, allowed)))]
pub fn seek_fields_allowed(kind: &str, turn: SeekField, ordinal: SeekField) -> bool {
    if kind == "output_change" {
        matches!(turn, SeekField::Int64) && matches!(ordinal, SeekField::Int64)
    } else {
        matches!(turn, SeekField::Absent) && matches!(ordinal, SeekField::Absent)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EvidenceIdentity<'a> {
    pub row_id: &'a str,
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub generation: &'a str,
    pub kind: &'a str,
    pub key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EvidenceHeader<'a> {
    pub identity: EvidenceIdentity<'a>,
    pub format: i64,
    pub through: i64,
    pub revision: i64,
}

// Rule — Accept exactly the requested evidence identity and a stored position covered by this head.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_evidence_record_header_rule(stored, expected, head, allowed)))]
pub fn record_allowed(
    stored: EvidenceHeader<'_>,
    expected: EvidenceIdentity<'_>,
    head: (i64, i64),
) -> bool {
    stored.format == 1
        && stored.identity.row_id == expected.row_id
        && stored.identity.agent == expected.agent
        && stored.identity.incarnation == expected.incarnation
        && stored.identity.generation == expected.generation
        && stored.identity.kind == expected.kind
        && stored.identity.key == expected.key
        && evidence_position_is_valid(stored.through, stored.revision, head.0, head.1)
}
