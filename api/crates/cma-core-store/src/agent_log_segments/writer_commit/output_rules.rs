//! Which output evidence one publication may write.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_rules_spec.rs");

/// At most three rows for each of 64 entries, and the one index read before them.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OUTPUT_ROWS: usize = 192;

/// The stored index of the latest turn covers exactly the captured log.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures output_index_position_rule(stored, through, current)))]
pub fn output_index_current(stored: Option<u64>, through: u64) -> bool {
    stored == Some(through)
}

/// A change is written once. The turn and tool rows follow the later entries of the batch.
#[cfg_attr(verus_keep_ghost, verus_spec(follows => ensures output_replan_rule(kind, follows)))]
pub fn follows_batch(kind: &str) -> bool {
    kind != "output_change"
}

/// A stored change is never overwritten, and a new turn has no stored index.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures output_first_write_rule(kind, stored, turn, through, open)))]
pub fn opens_output_row<T>(
    kind: &str,
    stored: Option<&T>,
    turn: Option<u64>,
    through: u64,
) -> bool {
    if stored.is_none() {
        return true;
    }
    if kind == "output_change" {
        return false;
    }
    match turn {
        Some(turn) => kind != "turn_output" || turn <= through,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OriginalRow<'a, T> {
    Kept(&'a T),
    Read,
}

/// An original row is read once. What the first read found is kept, also when it found nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(original => ensures output_original_rule(kept, original)))]
pub fn original_row<T>(kept: Option<&T>) -> OriginalRow<'_, T> {
    match kept {
        Some(row) => OriginalRow::Kept(row),
        None => OriginalRow::Read,
    }
}

/// One batch writes at most its own rows and reads one row more.
#[cfg_attr(verus_keep_ghost, verus_spec(within => ensures output_bounds_rule(writes, reads, within)))]
pub fn output_within(writes: usize, reads: usize) -> bool {
    writes <= OUTPUT_ROWS && reads <= OUTPUT_ROWS + 1
}
