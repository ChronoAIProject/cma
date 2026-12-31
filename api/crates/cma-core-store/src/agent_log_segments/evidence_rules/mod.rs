//! Numeric guards for output evidence and its retained head.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_OUTPUT_SEQUENCE: u64 = 9_007_199_254_740_991;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ToolChronology {
    pub turn: u64,
    pub start: u64,
    pub item_ordinal: u64,
    pub output: Option<u64>,
    pub terminal: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_tool_chronology(chronology, through, valid)))]
pub fn tool_chronology_is_valid(chronology: ToolChronology, through: u64) -> bool {
    through <= MAX_OUTPUT_SEQUENCE
        && chronology.turn > 0
        && chronology.start > chronology.turn
        && chronology.start <= through
        && chronology.item_ordinal < chronology.start - chronology.turn
        && match chronology.output {
            Some(sequence) => sequence > chronology.start && sequence <= through,
            None => true,
        }
        && match chronology.terminal {
            Some(sequence) => sequence >= chronology.start && sequence <= through,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_evidence_head_bounds(row_sequence, row_revision, head_sequence, head_revision, valid)))]
pub fn evidence_position_is_valid(
    row_sequence: i64,
    row_revision: i64,
    head_sequence: i64,
    head_revision: i64,
) -> bool {
    row_sequence >= 1
        && row_sequence <= head_sequence
        && row_revision >= 1
        && row_revision <= head_revision
}
