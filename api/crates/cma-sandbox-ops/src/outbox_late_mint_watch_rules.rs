//! Decide when a late mint watch starts, who may claim it and when it is closed.

use crate::outbox_late_mint_state::LateMintTargetStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_late_mint_watch_rules_spec.rs");

/// The two times that a new watch records. A time after the last one is the last one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchTimes {
    pub next_patrol_at_ms: i64,
    pub expires_at_ms: i64,
}

/// Rule — A watch starts with at least one target, a first patrol after its settlement and a horizon that does not end before that patrol.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_watch_times_rule(targets, settled_at_ms, initial_delay_ms, horizon_ms, result)))]
pub fn new_watch_times(
    targets: usize,
    settled_at_ms: i64,
    initial_delay_ms: i64,
    horizon_ms: i64,
) -> Option<WatchTimes> {
    if targets == 0 || initial_delay_ms <= 0 || horizon_ms < initial_delay_ms {
        return None;
    }
    Some(WatchTimes {
        next_patrol_at_ms: if settled_at_ms > i64::MAX - initial_delay_ms {
            i64::MAX
        } else {
            settled_at_ms + initial_delay_ms
        },
        expires_at_ms: if settled_at_ms > i64::MAX - horizon_ms {
            i64::MAX
        } else {
            settled_at_ms + horizon_ms
        },
    })
}

/// Rule — A stored watch names at least one target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_has_targets_rule(targets, result)))]
pub fn watch_has_targets(targets: usize) -> bool {
    targets != 0
}

/// Rule — Only an active watch is patrolled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_is_active_rule(status, result)))]
pub fn watch_is_active(status: &str) -> bool {
    status == "active"
}

/// What the stored revision of a watch says about its claims.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchRevision {
    Unclaimed,
    Claimed(u64),
    Malformed,
    Missing,
}

/// Rule — A claim revision starts at one. Only a watch without attempts and without a claim may have none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_revision_rule(attempts, revision, claimed, result)))]
pub fn watch_revision(attempts: u64, revision: Option<i64>, claimed: bool) -> WatchRevision {
    match revision {
        Some(revision) if revision > 0 => WatchRevision::Claimed(revision as u64),
        Some(_) => WatchRevision::Malformed,
        None if attempts != 0 || claimed => WatchRevision::Missing,
        None => WatchRevision::Unclaimed,
    }
}

/// Rule — A recorded claim ends at a time above zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_claim_lease_rule(lease_until_ms, result)))]
pub fn watch_claim_lease(lease_until_ms: i64) -> bool {
    lease_until_ms > 0
}

/// Rule — The stored revoked keys are exactly the revoked keys of the targets, at least one. Order and repetition do not count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revoked_keys_agree_rule(stored@, expected@, result)))]
pub fn revoked_keys_agree(stored: &[&str], expected: &[&str]) -> bool {
    if expected.len() == 0 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= stored@.len(),
        forall|i: int| 0 <= i < index ==> #[trigger] key_is_in(expected@, stored@[i]),
        decreases stored@.len() - index,
    ))]
    while index < stored.len() {
        let mut at = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            0 <= index < stored@.len(),
            0 <= at <= expected@.len(),
            forall|i: int| 0 <= i < at ==> (#[trigger] expected@[i])@ != stored@[index as int]@,
            decreases expected@.len() - at,
        ))]
        while at < expected.len() && expected[at] != stored[index] {
            at += 1;
        }
        if at == expected.len() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!key_is_in(expected@, stored@[index as int])); }
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= expected@.len(),
        forall|i: int| 0 <= i < index ==> #[trigger] key_is_in(stored@, expected@[i]),
        decreases expected@.len() - index,
    ))]
    while index < expected.len() {
        let mut at = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            0 <= index < expected@.len(),
            0 <= at <= stored@.len(),
            forall|i: int| 0 <= i < at ==> (#[trigger] stored@[i])@ != expected@[index as int]@,
            decreases stored@.len() - at,
        ))]
        while at < stored.len() && stored[at] != expected[index] {
            at += 1;
        }
        if at == stored.len() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!key_is_in(stored@, expected@[index as int])); }
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — Only the exhausted target status requires the full horizon before revocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures target_was_exhausted_rule(status, result)))]
pub fn target_was_exhausted(status: LateMintTargetStatus) -> bool {
    matches!(status, LateMintTargetStatus::Exhausted)
}

/// The evidence to read from the stored status of an ended watch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredWatchEnd {
    Exhausted,
    Revoked,
    Unknown,
}

/// Rule — Only an exact end label selects the corresponding evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_watch_end_rule(label, result)))]
pub fn stored_watch_end(label: &str) -> StoredWatchEnd {
    if label == "exhausted" {
        StoredWatchEnd::Exhausted
    } else if label == "revoked" {
        StoredWatchEnd::Revoked
    } else {
        StoredWatchEnd::Unknown
    }
}

/// What the evidence of one target says.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndedTarget {
    pub closed: bool,
    pub exhausted: bool,
}

/// How a watch says that it ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchEnd {
    Exhausted { at_ms: i64 },
    Revoked { in_time: bool, same_keys: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EndedWatch<'a> {
    pub claimed: bool,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub targets: &'a [EndedTarget],
    pub end: WatchEnd,
}

/// Rule — A list has an exhausted target when at least one of its targets says so.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures any_target_exhausted_rule(targets@, result)))]
pub fn any_target_exhausted(targets: &[EndedTarget]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= targets@.len(),
        forall|i: int| 0 <= i < index ==> !(#[trigger] targets@[i]).exhausted,
        decreases targets@.len() - index,
    ))]
    while index < targets.len() {
        if targets[index].exhausted {
            return true;
        }
        index += 1;
    }
    false
}

/// Rule — A watch is closed without a claim, with every target closed, and with the time and the keys that its kind of end requires.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closed_watch_rule(watch, result)))]
pub fn closed_watch(watch: EndedWatch<'_>) -> bool {
    if watch.claimed || watch.expires_at_ms <= watch.created_at_ms || watch.targets.len() == 0 {
        return false;
    }
    let mut index = 0;
    let mut all_exhausted = true;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= watch.targets@.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] watch.targets@[i]).closed,
        all_exhausted <==> forall|i: int| 0 <= i < index ==> (#[trigger] watch.targets@[i]).exhausted,
        decreases watch.targets@.len() - index,
    ))]
    while index < watch.targets.len() {
        let target = watch.targets[index];
        if !target.closed {
            return false;
        }
        all_exhausted = all_exhausted && target.exhausted;
        index += 1;
    }
    match watch.end {
        WatchEnd::Exhausted { at_ms } => all_exhausted && at_ms >= watch.expires_at_ms,
        WatchEnd::Revoked { in_time, same_keys } => in_time && same_keys,
    }
}
