//! Bounds and rows of the pages that an indexed output reader returns.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_pages_spec.rs");

/// The most output changes in one page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OUTPUT_PAGE_CHANGES: u16 = 8;
/// The most original source rows in one page or one point read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OUTPUT_PAGE_POINTS: usize = 32;

/// An indexed observer reads an ordinal page or a bounded page of original source rows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OutputPageKind {
    Changes,
    Source,
}

// Rule — Reject zero and keep each kind of page within its own original read budget.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures output_page_bound_rule(kind, limit, valid),
))]
pub fn valid_output_page_bound(kind: OutputPageKind, limit: u16) -> bool {
    let max = match kind {
        OutputPageKind::Changes => OUTPUT_PAGE_CHANGES,
        OutputPageKind::Source => OUTPUT_PAGE_POINTS as u16,
    };
    limit != 0 && limit <= max
}

// Rule — An ordinal page accounts for every remaining change up to its requested limit.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures output_change_coverage_rule(changes, from, limit, returned, valid),
))]
pub fn valid_output_change_coverage(changes: u64, from: u64, limit: u16, returned: usize) -> bool {
    let Some(remaining) = changes.checked_sub(from) else {
        return false;
    };
    returned as u64 == remaining.min(u64::from(limit))
}

// Rule — Source coverage starts no earlier than the turn boundary and ends at the certified head or the page limit.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures output_source_coverage_rule(turn, through, after, limit, returned, valid),
))]
pub fn valid_output_source_coverage(
    turn: u64,
    through: u64,
    after: u64,
    limit: u16,
    returned: usize,
) -> bool {
    if after < turn.saturating_sub(1) || after > through {
        return false;
    }
    returned as u64 == (through - after).min(u64::from(limit))
}

// Rule — A point read names a nonempty bounded list of original sequences in strict order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures output_point_references_rule(sequences@, valid),
))]
pub fn valid_output_point_references(sequences: &[u64]) -> bool {
    if sequences.is_empty() || sequences.len() > OUTPUT_PAGE_POINTS {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 < sequences@.len() <= OUTPUT_PAGE_POINTS,
            forall |i: int| 0 < i < index ==> sequences@[i - 1] < #[trigger] sequences@[i],
    ))]
    for index in 1..sequences.len() {
        if sequences[index - 1] >= sequences[index] {
            return false;
        }
    }
    true
}

// Rule — A point read returns exactly the requested rows of the same Agent, in the requested order, and none after the certified head.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures output_points_rule(requested@, returned@, same_agent, through, matched),
))]
pub fn output_points_match(
    requested: &[u64],
    returned: &[u64],
    same_agent: bool,
    through: u64,
) -> bool {
    if !same_agent || returned.len() != requested.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= requested@.len(),
            returned@.len() == requested@.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] returned@[i] == requested@[i] && returned@[i] <= through,
        decreases requested@.len() - index,
    ))]
    while index < requested.len() {
        if returned[index] != requested[index] || returned[index] > through {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Each row of a source page belongs to the same Agent and follows the page position without a gap.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures output_source_row_rule(after, offset, sequence, same_agent, valid),
))]
pub fn valid_output_source_row(after: u64, offset: u64, sequence: u64, same_agent: bool) -> bool {
    same_agent && sequence > after && sequence - after - 1 == offset
}

// Rule — Each change of an ordinal page belongs to the same turn and has the next ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures output_change_row_rule(from, offset, ordinal, same_turn, valid),
))]
pub fn valid_output_change_row(from: u64, offset: u64, ordinal: u64, same_turn: bool) -> bool {
    same_turn && ordinal >= from && ordinal - from == offset
}
