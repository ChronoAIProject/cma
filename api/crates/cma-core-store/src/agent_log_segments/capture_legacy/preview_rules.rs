#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("preview_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreviewRoute {
    Complete,
    Suffix(Option<usize>),
}

/// Only a longer history needs a suffix, with the recorded proof reads charged to it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_preview_route_rule(through, max, before_proof, reads, result),
))]
pub fn preview_route(through: u64, max: u64, before_proof: usize, reads: usize) -> PreviewRoute {
    if through <= max {
        PreviewRoute::Complete
    } else {
        PreviewRoute::Suffix(reads.checked_sub(before_proof))
    }
}

/// A missing source row is valid only for the final absence witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_preview_absence_rule(offset, through, result),
))]
pub fn preview_absence(offset: u64, through: u64) -> bool {
    offset == through
}

/// A present source row belongs to the same Agent and exact next position.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_preview_row_rule(agent, stored, offset, through, sequence, result),
))]
pub fn preview_row(agent: &str, stored: &str, offset: u64, through: u64, sequence: u64) -> bool {
    offset < through && agent == stored && sequence == offset + 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplyEvidence {
    pub sequence: u64,
    pub turn: u64,
}

/// Choose the turn from the first matching original assistant message evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_preview_reply_rule(changes@, sequence, result),
))]
pub fn reply_turn(changes: &[ReplyEvidence], sequence: u64) -> Option<(usize, u64)> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= changes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] changes@[i].sequence != sequence,
        decreases changes.len() - index,
    ))]
    while index < changes.len() {
        if changes[index].sequence == sequence {
            return Some((index, changes[index].turn));
        }
        index += 1;
    }
    None
}
