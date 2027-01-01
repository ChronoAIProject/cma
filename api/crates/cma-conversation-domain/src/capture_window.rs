//! Bounds on the retained history examined to establish an output advance.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_window_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_OUTPUT_ADVANCE_REVISIONS: u64 = 64;

// Rule — Accept a strictly advancing revision and source position within their separate bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures capture_window_rule(before_revision, after_revision, after_seq, through_seq, max_entries, accepted),
))]
pub fn permits_capture_window(
    before_revision: u64,
    after_revision: u64,
    after_seq: u64,
    through_seq: u64,
    max_entries: u64,
) -> bool {
    matches!(
        after_revision.checked_sub(before_revision),
        Some(1..=MAX_OUTPUT_ADVANCE_REVISIONS)
    ) && matches!(through_seq.checked_sub(after_seq), Some(count) if count > 0 && count <= max_entries)
}

// Rule — A captured turn is positive, already recorded and no later than the active turn when present.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures captured_turn_rule(turn, last_seq, active_turn, accepted),
))]
pub fn permits_captured_turn(turn: u64, last_seq: u64, active_turn: Option<u64>) -> bool {
    if turn == 0 || turn > last_seq {
        return false;
    }
    match active_turn {
        Some(active) => turn <= active,
        None => true,
    }
}

// Rule — A captured batch covers exactly the recorded advance and stays within the revision and row bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures captured_batch_rule(before_revision, after_revision, after_seq, through_seq, count, max_entries, accepted),
))]
pub fn permits_captured_batch(
    before_revision: u64,
    after_revision: u64,
    after_seq: u64,
    through_seq: u64,
    count: u64,
    max_entries: u64,
) -> bool {
    matches!(
        after_revision.checked_sub(before_revision),
        Some(1..=MAX_OUTPUT_ADVANCE_REVISIONS)
    ) && count <= max_entries
        && after_seq.checked_add(count) == Some(through_seq)
}

// Rule — The row belongs to this Agent, has a recorded timestamp and occupies the exact position in the interval.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures captured_row_rule(agent, row_agent, after_seq, offset, row_seq, appended_at, accepted),
))]
pub fn captured_row_matches(
    agent: &str,
    row_agent: &str,
    after_seq: u64,
    offset: u64,
    row_seq: u64,
    appended_at: &str,
) -> bool {
    agent == row_agent
        && !appended_at.is_empty()
        && row_seq > after_seq
        && row_seq - after_seq - 1 == offset
}
