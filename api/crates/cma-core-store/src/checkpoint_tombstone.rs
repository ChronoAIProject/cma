//! Decoded checkpoint tombstone identity, schedule and retry decisions.

use crate::{rules::lower_hex_64, DOCUMENT_SCHEMA_VERSION};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_tombstone_spec.rs");

/// The row has one positive timestamp in its current retry or fenced phase.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_tombstone_schedule_rule(attempts, next_attempt_ms, fenced_at_ms, valid)
))]
pub fn checkpoint_tombstone_schedule_valid(
    attempts: i64,
    next_attempt_ms: Option<i64>,
    fenced_at_ms: Option<i64>,
) -> bool {
    if attempts < 0 || attempts > 20 {
        return false;
    }
    match (next_attempt_ms, fenced_at_ms) {
        (Some(time), None) | (None, Some(time)) => time > 0,
        _ => false,
    }
}

/// Return the next persisted attempt without passing the original cap.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures checkpoint_tombstone_attempt_rule(attempts, next)
))]
pub fn checkpoint_tombstone_next_attempt(attempts: i64) -> i64 {
    if attempts >= 19 {
        20
    } else {
        attempts + 1
    }
}

/// Preserve the historical retry delay, capped at one hour, and saturate the BSON time.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures checkpoint_tombstone_retry_time_rule(now_ms, attempts, next)
))]
pub fn checkpoint_tombstone_retry_time(now_ms: i64, attempts: i64) -> i64 {
    let delay_ms = match attempts {
        1 => 120_000,
        2 => 240_000,
        3 => 480_000,
        4 => 960_000,
        5 => 1_920_000,
        6.. => 3_600_000,
        _ => 60_000,
    };
    if now_ms > i64::MAX - delay_ms {
        i64::MAX
    } else {
        now_ms + delay_ms
    }
}

/// Accept the historical checkpoint prefix followed by 32 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_tombstone_id_rule(id@, valid)
))]
pub fn checkpoint_tombstone_id_valid(id: &[u8]) -> bool {
    if id.len() != 36 || id[0] != b'c' || id[1] != b'p' || id[2] != b'a' || id[3] != b'_' {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 4 <= index <= 36, id@.len() == 36,
            forall |i: int| 4 <= i < index ==> checkpoint_tombstone_hex_digit(#[trigger] id@[i]),
        decreases 36 - index,
    ))]
    while index < 36 {
        let byte = id[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

/// Match the parsed object base against the exact durable checkpoint identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures checkpoint_tombstone_key_rule(base, id, matches)
))]
pub fn checkpoint_tombstone_key_matches(base: &str, id: &str) -> bool {
    let mut expected = id.to_owned();
    expected.push_str(".cma");
    base == expected.as_str()
}

/// Treat an uncertain commit as successful only with its exact retained key and no manifest.
#[cfg_attr(verus_keep_ghost, verus_spec(reconciled =>
    ensures checkpoint_tombstone_reconciliation_rule(manifest_absent, retained, expected, reconciled)
))]
pub fn checkpoint_tombstone_reconciled(
    manifest_absent: bool,
    retained: Option<&str>,
    expected: &str,
) -> bool {
    if !manifest_absent {
        return false;
    }
    match retained {
        Some(key) => key == expected,
        None => false,
    }
}

/// Admit a tombstone only after one historical manifest was removed.
#[cfg_attr(verus_keep_ghost, verus_spec(removed =>
    ensures checkpoint_tombstone_manifest_removed_rule(deleted, removed)
))]
pub fn checkpoint_tombstone_manifest_removed(deleted: u64) -> bool {
    deleted == 1
}

/// Finalization may start only after an unheld archive read. Preserve its failure.
#[cfg_attr(verus_keep_ghost, verus_spec(finalize =>
    ensures checkpoint_tombstone_archive_hold_rule(reply, finalize)
))]
pub fn checkpoint_tombstone_may_finalize<E>(reply: Result<bool, E>) -> Result<bool, E> {
    match reply {
        Ok(held) => Ok(!held),
        Err(error) => Err(error),
    }
}

/// Retire a retry schedule only when storage confirmed the deletion fence.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures checkpoint_tombstone_finalization_rule(reply, confirmed)
))]
pub fn checkpoint_tombstone_finalization_confirmed<E>(reply: &Result<bool, E>) -> bool {
    matches!(reply, Ok(true))
}

/// Accept the exact schema used by the stored tombstone row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_tombstone_schema_rule(version, valid)
))]
pub fn checkpoint_tombstone_schema_valid(version: i64) -> bool {
    version == DOCUMENT_SCHEMA_VERSION
}

/// Locate the object name after the historical namespace and owner digest.
#[cfg_attr(verus_keep_ghost, verus_spec(name =>
    ensures checkpoint_tombstone_object_name_rule(key@, name)
))]
pub fn checkpoint_tombstone_object_name_offset(key: &[u8]) -> Option<usize> {
    let prefix = b"cma/checkpoints/";
    let owner_start = prefix.len();
    let owner_end = owner_start + 64;
    if key.len() <= owner_end || key[owner_end] != b'/' {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= owner_start, owner_start == 16, owner_end == 80,
            owner_end < key.len(), key@[80] == b'/',
            prefix@ == b"cma/checkpoints/"@,
            forall |i: int| 0 <= i < index ==> #[trigger] key@[i] == prefix@[i],
        decreases owner_start - index,
    ))]
    while index < owner_start {
        if key[index] != prefix[index] {
            return None;
        }
        index += 1;
    }
    if !lower_hex_64(&key[owner_start..owner_end]) {
        return None;
    }
    Some(owner_end + 1)
}

/// Row field, comparison, order and size of the cleanup page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DueTombstones<T> {
    pub field: &'static str,
    pub comparison: &'static str,
    pub through: T,
    pub order: [(&'static str, i32); 2],
    pub limit: i64,
}

/// Rule — A cleanup page holds the first 64 rows whose retry time has come, the earliest first.
#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures due_tombstones_rule(now, page)))]
pub fn due_tombstones<T>(now: T) -> DueTombstones<T> {
    DueTombstones {
        field: "next_attempt_at",
        comparison: "$lte",
        through: now,
        order: [("next_attempt_at", 1), ("_id", 1)],
        limit: 64,
    }
}

/// Observed fields of the row that a confirmed deletion retires, and the change to it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TombstoneSettlement<'a, T> {
    pub id: (&'static str, &'a str),
    pub object_key: (&'static str, &'a str),
    pub attempts: (&'static str, i64),
    pub retry: (&'static str, Option<T>),
    pub fence: (&'static str, T),
    pub cleared: &'static str,
}

/// Rule — A confirmed deletion retires only the observed row in its observed attempt, and fences it at the given time.
#[cfg_attr(verus_keep_ghost, verus_spec(settlement => ensures tombstone_settlement_rule(id, object_key, attempts, retry, now, settlement)))]
pub fn tombstone_settlement<'a, T>(
    id: &'a str,
    object_key: &'a str,
    attempts: i64,
    retry: Option<T>,
    now: T,
) -> TombstoneSettlement<'a, T> {
    TombstoneSettlement {
        id: ("_id", id),
        object_key: ("object_key", object_key),
        attempts: ("attempts", attempts),
        retry: ("next_attempt_at", retry),
        fence: ("deletion_fenced_at", now),
        cleared: "next_attempt_at",
    }
}

/// A stored row names a deletable object only with the known schema, its own identity in the object key and one valid schedule.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires checkpoint_tombstone_named(version, id, key) ==> single_base_answer(base),
    ensures checkpoint_tombstone_accepted_rule(version, id, key, base, attempts, next_attempt_ms, fenced_at_ms, accepted)
))]
pub fn checkpoint_tombstone_accepted<'a, B: FnOnce(usize) -> Option<&'a str>>(
    version: i64,
    id: &str,
    key: &[u8],
    base: B,
    attempts: i64,
    next_attempt_ms: Option<i64>,
    fenced_at_ms: Option<i64>,
) -> bool {
    if !checkpoint_tombstone_schema_valid(version) || !checkpoint_tombstone_id_valid(id.as_bytes())
    {
        return false;
    }
    let Some(offset) = checkpoint_tombstone_object_name_offset(key) else {
        return false;
    };
    let Some(base) = base(offset) else {
        return false;
    };
    checkpoint_tombstone_key_matches(base, id)
        && checkpoint_tombstone_schedule_valid(attempts, next_attempt_ms, fenced_at_ms)
}
