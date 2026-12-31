//! Decide which child fences a checkpoint begin records and later confirms.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("checkpoint_receipt_rules_spec.rs");

/// Rule — Only the transition into a checkpoint capture records its children.
#[cfg_attr(verus_keep_ghost, verus_spec(begins => ensures begins_checkpoint_capture_rule(capturing, next_captures, begins)))]
pub fn begins_checkpoint_capture(capturing: bool, next_captures: bool) -> bool {
    !capturing && next_captures
}

/// Rule — A child is recorded only with the positive fence that this begin wrote.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures written_capture_fence_rule(stored, fence)))]
pub fn written_capture_fence(stored: Option<i64>) -> Option<i64> {
    match stored {
        Some(fence) if fence >= 1 => Some(fence),
        _ => None,
    }
}

/// Rule — A receipt confirms nothing in another database.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures receipt_database_matches_rule(recorded, current, same)))]
pub fn receipt_database_matches(recorded: &str, current: &str) -> bool {
    recorded == current
}

/// Rule — A recorded child is confirmed only by the same content under the same fence.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures captured_child_confirmed_rule(same_content, stored, recorded, confirmed)))]
pub fn captured_child_confirmed(same_content: bool, stored: Option<i64>, recorded: i64) -> bool {
    same_content && matches!(stored, Some(fence) if fence == recorded)
}
