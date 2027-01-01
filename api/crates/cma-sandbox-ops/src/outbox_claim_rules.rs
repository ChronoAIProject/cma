//! Decide which page of due rows is read, and when a row may be claimed and tried again.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_claim_rules_spec.rs");

/// What a page of due rows asks the store for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboxPage {
    Read,
    Empty,
    UnknownShard,
    TooLarge,
}

/// Rule — A page names only known shards, which is asked first, and at most 32 rows. Without a shard or a place it is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_page_rule(shards@, known, limit, result)))]
pub fn outbox_page(shards: &[u16], known: u16, limit: u16) -> OutboxPage {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= shards@.len(),
        forall|i: int| 0 <= i < index ==> #[trigger] shards@[i] < known,
        decreases shards@.len() - index,
    ))]
    while index < shards.len() {
        if shards[index] >= known {
            return OutboxPage::UnknownShard;
        }
        index += 1;
    }
    if limit > 32 {
        OutboxPage::TooLarge
    } else if limit == 0 || index == 0 {
        OutboxPage::Empty
    } else {
        OutboxPage::Read
    }
}

/// Rule — A claim ends after it starts, and it takes only a row that is due.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_admitted_rule(now_ms, lease_until_ms, next_at_ms, result)))]
pub fn claim_admitted(now_ms: i64, lease_until_ms: i64, next_at_ms: i64) -> bool {
    lease_until_ms > now_ms && next_at_ms <= now_ms
}

/// Rule — The next attempt lies after the present one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_due_rule(now_ms, next_at_ms, result)))]
pub fn retry_due(now_ms: i64, next_at_ms: i64) -> bool {
    next_at_ms > now_ms
}
