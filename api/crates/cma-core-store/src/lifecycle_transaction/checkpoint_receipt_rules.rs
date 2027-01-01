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
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires crate::rules::answers_one_result_for(same, actual, recorded),
    ensures captured_child_confirmed_rule(actual, recorded, same, stored, fence, confirmed)
))]
pub fn captured_child_confirmed<C>(
    actual: C,
    recorded: C,
    same: impl FnOnce(C, C) -> bool,
    stored: Option<i64>,
    fence: i64,
) -> bool {
    same(actual, recorded) && matches!(stored, Some(stored) if stored == fence)
}

/// One Agent as the begin of the checkpoint recorded it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CapturedRecord<A, S> {
    pub agent: A,
    pub source: S,
    pub fence: i64,
}

/// Rule — A recorded Agent needs the same record first and then the same log source, both under its fence. The source is read only for the same record.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires
        crate::rules::answers_one_result_for(same_agent, actual, recorded.agent),
        crate::rules::answers_yes(same_agent, actual, recorded.agent) ==> crate::rules::answers_one_result(source),
        forall|found: S| #[trigger] source.ensures((), Ok::<S, E>(found)) ==> crate::rules::answers_one_result_for(same_source, found, recorded.source),
    ensures captured_agent_confirmed_rule(actual, recorded, same_agent, source, same_source, stored, confirmed)
))]
pub fn captured_agent_confirmed<A, S, R, E>(
    actual: A,
    recorded: CapturedRecord<A, R>,
    same_agent: impl FnOnce(A, A) -> bool,
    source: impl FnOnce() -> Result<S, E>,
    same_source: impl FnOnce(S, R) -> bool,
    stored: Option<i64>,
) -> Result<bool, E> {
    if !same_agent(actual, recorded.agent) {
        return Ok(false);
    }
    match source() {
        Ok(found) => {
            let fence = recorded.fence;
            Ok(same_source(found, recorded.source)
                && matches!(stored, Some(stored) if stored == fence))
        }
        Err(error) => Err(error),
    }
}
