//! Validation and revision selection for durable progress checkpoints.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoints_spec.rs");

use crate::proof_annotations::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CheckpointAction {
    Reuse,
    Advance,
    Conflict,
}

/// Rule — Reuse finished or newer records. Advance an unfinished exact revision and refuse a future request.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures checkpoint_action_rule(revision, expected, finished, action)))]
pub fn checkpoint_action(revision: i64, expected: i64, finished: bool) -> CheckpointAction {
    if finished || revision > expected {
        CheckpointAction::Reuse
    } else if revision == expected {
        CheckpointAction::Advance
    } else {
        CheckpointAction::Conflict
    }
}

/// Rule — Every outcome count is nonnegative and their sum equals the total.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures checkpoint_counts_rule(counts, total, valid)))]
pub fn checkpoint_counts_valid(counts: &[i64], total: i64) -> bool {
    let mut remaining = total;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= counts.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] counts@[i] >= 0,
            total as int - remaining as int
                == count_sum_from(counts@, 0) as int - count_sum_from(counts@, index as int) as int,
        decreases counts.len() - index
    ))]
    while index < counts.len() {
        let count = counts[index];
        if count < 0 || count > remaining {
            proof! {
                if nonnegative_from(counts@, 0) {
                    assert(count >= 0);
                    assert(count_sum_from(counts@, index as int) >= count);
                }
            }
            return false;
        }
        proof! {
            assert(count_sum_from(counts@, index as int)
                == count as nat + count_sum_from(counts@, index as int + 1));
        }
        remaining -= count;
        index += 1;
    }
    proof! {
        assert(nonnegative_from(counts@, 0));
        assert(count_sum_from(counts@, index as int) == 0);
    }
    remaining == 0
}

/// Rule — Completion requires a finished checkpoint, no unresolved counts and no failed prerequisite.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures checkpoint_completion_rule(finished, pending, errors, unobserved, prerequisite, complete)))]
pub fn checkpoint_complete(
    finished: bool,
    pending: i64,
    errors: i64,
    unobserved: i64,
    prerequisite: Option<bool>,
) -> bool {
    finished && pending == 0 && errors == 0 && unobserved == 0 && prerequisite != Some(false)
}
