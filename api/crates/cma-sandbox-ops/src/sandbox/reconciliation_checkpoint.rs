//! Read the startup cursor for the current placement.

use cma_sandbox_domain::placement::{ScopedCursor, WorkScope};
use cma_types::content_digest::order::compare;
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_checkpoint_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredPosition<'a> {
    Null,
    Text(&'a str),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CheckpointRead<'a> {
    Beginning,
    After(&'a str),
    Complete,
    Conflict,
    Corrupt,
}

// Rule — Restart a predecessor placement, refuse a future placement, and resume only a valid position in the current placement.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures reconciliation_checkpoint_read_rule(stored_revision, placement_revision, position, read)))]
pub fn read_checkpoint<'a>(
    stored_revision: u64,
    placement_revision: u64,
    position: StoredPosition<'a>,
) -> CheckpointRead<'a> {
    if stored_revision < placement_revision {
        return CheckpointRead::Beginning;
    }
    if stored_revision > placement_revision {
        return CheckpointRead::Conflict;
    }
    match position {
        StoredPosition::Null => CheckpointRead::Complete,
        StoredPosition::Text(after) if !after.is_empty() => CheckpointRead::After(after),
        _ => CheckpointRead::Corrupt,
    }
}

// Rule — A checkpoint advances only from current custody to a strictly later nonempty cursor in that same placement, or to completion.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reconciliation_checkpoint_advance_rule(scope, previous, next, allowed)))]
pub fn advance_checkpoint(
    scope: &WorkScope<'_>,
    previous: Option<ScopedCursor<&[u8]>>,
    next: Option<ScopedCursor<&[u8]>>,
) -> bool {
    if let Some(previous) = previous.as_ref() {
        if !scope.accepts_cursor(previous) {
            return false;
        }
    }
    let Some(next) = next else {
        return true;
    };
    if !scope.accepts_cursor(&next) || next.after.is_empty() {
        return false;
    }
    let Some(previous) = previous else {
        return true;
    };
    let left = previous.after;
    let right = next.after;
    let order = compare(left, right);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use cma_types::content_digest::order::{first_difference, lex_less, symbol};
        if !(order is Less) && lex_less(left@, right@) {
            let i = choose|i: int| first_difference(left@, right@, i);
            if order is Equal {
                assert(left@ == right@);
                assert(symbol(left@, i) == symbol(right@, i));
            } else {
                let j = choose|j: int| first_difference(right@, left@, j);
                if i < j {
                    assert(symbol(right@, i) == symbol(left@, i));
                } else if j < i {
                    assert(symbol(left@, j) == symbol(right@, j));
                }
            }
            assert(false);
        }
    }
    matches!(order, Ordering::Less)
}

// Rule — Only one matched membership row confirms the checkpoint write.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures reconciliation_checkpoint_written_rule(matched_count, confirmed)))]
pub fn checkpoint_written(matched_count: u64) -> bool {
    matched_count == 1
}
