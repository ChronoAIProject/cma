//! Read the startup cursor for the current placement.

use cma_sandbox_domain::placement::{ScopedCursor, WorkScope};
use cma_types::content_digest::order::compare;
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_checkpoint_spec.rs");

// Verus uses the same lexicographic argument at both cursor comparisons.
macro_rules! prove_less_order {
    ($left:ident, $right:ident, $order:ident) => {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            use cma_types::content_digest::order::{first_difference, lex_less, symbol};

            let left = $left@;
            let right = $right@;
            let order = $order;
            assert((order is Less) <==> lex_less(left, right)) by {
                if !(order is Less) && lex_less(left, right) {
                    let i = choose|i: int| first_difference(left, right, i);
                    if order is Equal {
                        assert(left == right);
                        assert(symbol(left, i) == symbol(right, i));
                    } else {
                        let j = choose|j: int| first_difference(right, left, j);
                        if i < j {
                            assert(symbol(right, i) == symbol(left, i));
                        } else if j < i {
                            assert(symbol(left, j) == symbol(right, j));
                        }
                    }
                    assert(false);
                }
            }
        }
    };
}

pub(crate) use prove_less_order;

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
    prove_less_order!(left, right, order);
    matches!(order, Ordering::Less)
}

// Rule — Only one matched membership row confirms the checkpoint write.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures reconciliation_checkpoint_written_rule(matched_count, confirmed)))]
pub fn checkpoint_written(matched_count: u64) -> bool {
    matched_count == 1
}

// Rule — Placement is current only for the exact member, protocol, placement revision and ordered shard assignments.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures reconciliation_scope_rule(expected, observed, current)))]
pub fn same_scope(expected: &WorkScope<'_>, observed: &WorkScope<'_>) -> bool {
    if expected.member_instance_id != observed.member_instance_id
        || expected.protocol != observed.protocol
        || expected.placement_revision != observed.placement_revision
    {
        return false;
    }
    let before = expected.buckets;
    let after = observed.buckets;
    if before.len() != after.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        before@.len() == after@.len(),
        before@ == expected.buckets@,
        after@ == observed.buckets@,
        expected.member_instance_id@ == observed.member_instance_id@,
        expected.protocol == observed.protocol,
        expected.placement_revision == observed.placement_revision,
        forall|i: int| 0 <= i < index ==> #[trigger] before@[i] == after@[i],
    ))]
    for index in 0..before.len() {
        if before[index] != after[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(expected.buckets@[index as int] != observed.buckets@[index as int]);
                assert(expected.buckets@ != observed.buckets@);
            }
            return false;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(before@ =~= after@); }
    true
}

// Rule — A discovered row must advance past the previous ID and its canonical shard must be assigned to the startup scope.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures startup_page_row_rule(previous, id, scope, shard, allowed)))]
pub fn startup_page_row(
    previous: Option<&[u8]>,
    id: &[u8],
    scope: &WorkScope<'_>,
    shard: u16,
) -> bool {
    if let Some(previous) = previous {
        let order = compare(previous, id);
        prove_less_order!(previous, id, order);
        if !matches!(order, Ordering::Less) {
            return false;
        }
    }
    scope.accepts_placement(scope.placement_revision, shard, shard)
}

// Rule — The page must respect the requested limit and its optional continuation must identify its last returned row.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures startup_page_end_rule(items, limit, last, next, allowed)))]
pub fn startup_page_end(items: usize, limit: u16, last: Option<&str>, next: Option<&str>) -> bool {
    items <= usize::from(limit) && (next.is_none() || (items != 0 && last == next))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BINDING_CONCURRENCY: usize = 8;

// Rule — Parallel binding needs an actual headroom observation covering every independent runtime handle.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures startup_binding_headroom_rule(handles, headroom, limit)))]
pub fn startup_binding_limit(handles: usize, headroom: Option<usize>) -> usize {
    match headroom {
        Some(slots) if slots >= handles => BINDING_CONCURRENCY,
        _ => 1,
    }
}
