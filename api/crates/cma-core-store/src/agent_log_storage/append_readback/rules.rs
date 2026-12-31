//! Which stored entry settles an append or starts a turn.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A turn is named after the position of its first entry.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures append_turn_start_rule(turn, sequence, valid)))]
pub fn turn_start_valid(turn: u64, sequence: u64) -> bool {
    turn == sequence
}

/// An Agent that has not reached the entry has not stored it.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures append_reached_rule(last, expected, stored)))]
pub fn append_is_stored(last: u64, expected: u64) -> bool {
    last >= expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppendStep {
    Other,
    Found,
    Changed,
}

/// The entry at the expected position is exactly the appended one, or the log changed.
/// `positions` and `entries` are the stored value and the expected one.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires forall |left: &'a E, right: &'a E| #[trigger] equal.requires((left, right)),
        crate::rules::single_answer(equal, entries),
    ensures append_step_rule(positions, entries, equal, step),
))]
pub fn append_step<'a, E, F: Fn(&'a E, &'a E) -> bool>(
    positions: (u64, u64),
    entries: (&'a E, &'a E),
    equal: F,
) -> AppendStep {
    if positions.0 != positions.1 {
        AppendStep::Other
    } else if equal(entries.0, entries.1) {
        AppendStep::Found
    } else {
        AppendStep::Changed
    }
}
