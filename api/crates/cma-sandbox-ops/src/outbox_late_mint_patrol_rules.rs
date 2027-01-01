//! Decide how a late mint watch is claimed and ended, and which watches still hold an erasure.

use crate::outbox_late_mint_watch_rules::EndedTarget;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_late_mint_patrol_rules_spec.rs");

// Rule — A missing watch is closed. A present watch must be a document that proves its end.
#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures stored_watch_closed_rule(watch, closed)))]
pub fn stored_watch_closed(watch: Option<Option<bool>>) -> bool {
    match watch {
        None => true,
        Some(None) => false,
        Some(Some(valid)) => valid,
    }
}

/// The revision under which the next claim writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextWatchRevision {
    Claim(i64),
    Exhausted,
    Missing,
}

/// Rule — The next claim counts one further than the last. The first claim is one, and only a watch without attempts and without a stored claim or revision may have it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_watch_revision_rule(last, attempts, claim_stored, revision_stored, result)))]
pub fn next_watch_revision(
    last: Option<i64>,
    attempts: u64,
    claim_stored: bool,
    revision_stored: bool,
) -> NextWatchRevision {
    match last {
        Some(last) if last == i64::MAX => NextWatchRevision::Exhausted,
        Some(last) => NextWatchRevision::Claim(last + 1),
        None if attempts == 0 && !claim_stored && !revision_stored => NextWatchRevision::Claim(1),
        None => NextWatchRevision::Missing,
    }
}

/// Rule — A watch ends as revoked with at least one revoked key and with every target closed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_ends_revoked_rule(revoked_keys, targets@, result)))]
pub fn watch_ends_revoked(revoked_keys: usize, targets: &[EndedTarget]) -> bool {
    if revoked_keys == 0 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= targets@.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] targets@[i]).closed,
        decreases targets@.len() - index,
    ))]
    while index < targets.len() {
        if !targets[index].closed {
            return false;
        }
        index += 1;
    }
    true
}

/// How one target ended, with the numbers of its recorded keys.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmptyTarget {
    pub exhausted: bool,
    pub observed_keys: usize,
    pub revoked_keys: usize,
}

/// Rule — A watch ends as exhausted when every target is exhausted and no target records a key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_ends_exhausted_rule(targets@, result)))]
pub fn watch_ends_exhausted(targets: &[EmptyTarget]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= targets@.len(),
        forall|i: int| 0 <= i < index ==> target_is_empty(#[trigger] targets@[i]),
        decreases targets@.len() - index,
    ))]
    while index < targets.len() {
        let target = targets[index];
        if !target.exhausted || target.observed_keys != 0 || target.revoked_keys != 0 {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — The rows that still hold an erasure are exactly the places of the rows without a closed watch, in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_watches_rule(closed@, result@)))]
pub fn open_watches(closed: &[bool]) -> Vec<usize> {
    let mut open = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= closed@.len(),
        open@.map_values(|place: usize| place as int) =~= open_places(closed@, index as int),
        decreases closed@.len() - index,
    ))]
    while index < closed.len() {
        if !closed[index] {
            open.push(index);
        }
        index += 1;
    }
    open
}
