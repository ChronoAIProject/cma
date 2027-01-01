//! Snapshot read limits and projection identity checks.

use crate::usage_outbox_rules::same_outbox_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_index_reader_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures
    measured_index_support_window_rule(from, to, cutoff, support, window)
))]
pub fn measured_index_support_window(from: u64, to: u64, cutoff: u64, support: u64) -> (u64, u64) {
    let lower = if from >= support { from - support } else { 0 };
    let upper = to as u128 + support as u128;
    let clipped = if upper > cutoff as u128 { cutoff } else { upper as u64 };
    (lower, clipped)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    measured_index_read_span_rule(from, to, max, allowed)
))]
pub fn measured_index_read_span(from: u64, to: u64, max: u64) -> bool {
    from <= to && to - from <= max
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexedReadCount {
    pub counted: Option<usize>,
    pub within_limit: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_index_count_read_rule(current, added, max, &result)
))]
pub fn measured_index_count_read(current: usize, added: usize, max: usize) -> IndexedReadCount {
    match current.checked_add(added) {
        Some(count) => IndexedReadCount { counted: Some(count), within_limit: count <= max },
        None => IndexedReadCount { counted: None, within_limit: false },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IndexedBucketCoordinate<'a> {
    pub generation: u64,
    pub hour: u64,
    pub series: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_same_bucket_rule(expected, observed, same)
))]
pub fn measured_index_same_bucket(
    expected: IndexedBucketCoordinate<'_>,
    observed: IndexedBucketCoordinate<'_>,
) -> bool {
    expected.generation == observed.generation
        && expected.hour == observed.hour
        && same_outbox_text(Some(expected.series), Some(observed.series))
}

#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires retained_id@ == expected_id@ ==> measured_index_single_answer_ready(compare),
    ensures measured_index_reconciled_source_rule(retained_id, expected_id, compare, same)
))]
pub fn measured_index_reconciled_source<Compare: FnOnce() -> bool>(
    retained_id: &str,
    expected_id: &str,
    compare: Compare,
) -> bool {
    same_outbox_text(Some(retained_id), Some(expected_id)) && compare()
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_same_leaf_rule(retained, observed, same)
))]
pub fn measured_index_same_leaf(retained: Option<&str>, observed: &str) -> bool {
    same_outbox_text(retained, Some(observed))
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    requires
        measured_index_same_bucket_rule(requested, observed, true) ==> measured_index_single_answer_ready(leaf),
        measured_index_same_bucket_rule(requested, observed, true)
            && measured_index_single_answer(leaf, Ok(true)) ==> measured_index_single_answer_ready(scope),
    ensures measured_index_verified_projection_rule(requested, observed, leaf, scope, selected)
))]
pub fn measured_index_verified_projection<E, Leaf, Scope>(
    requested: IndexedBucketCoordinate<'_>,
    observed: IndexedBucketCoordinate<'_>,
    leaf: Leaf,
    scope: Scope,
) -> Result<bool, E>
where
    Leaf: FnOnce() -> Result<bool, E>,
    Scope: FnOnce() -> Result<bool, E>,
{
    if !measured_index_same_bucket(requested, observed) || !leaf()? {
        return Ok(false);
    }
    scope()
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures
    measured_index_bucket_probe_rule(leaves, max, limit)
))]
pub fn measured_index_bucket_probe(leaves: usize, max: usize) -> Option<i64> {
    if leaves > max || leaves as u128 >= i64::MAX as u128 {
        return None;
    }
    Some(leaves as i64 + 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures
    measured_index_inclusive_time_rule(start, end, timestamp, covered)
))]
pub fn measured_index_inclusive_time(start: u64, end: u64, timestamp: u64) -> bool {
    start <= timestamp && timestamp <= end
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
    measured_index_source_count_rule(projections, originals, complete)
))]
pub fn measured_index_source_count(projections: usize, originals: usize) -> bool {
    originals == projections
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_shard_identity_rule(expected, observed, same)
))]
pub fn measured_index_shard_identity(expected: Option<u8>, observed: u8) -> bool {
    match expected {
        Some(shard) => shard == observed,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires permit_segment.is_none() ==> measured_index_single_answer_ready(discover),
    ensures measured_index_legacy_scope_rule(permit_segment, discover, allowed)
))]
pub fn measured_index_legacy_scope<E, Discover: FnOnce() -> Result<bool, E>>(
    permit_segment: Option<u8>,
    discover: Discover,
) -> Result<bool, E> {
    if permit_segment.is_some() {
        return Ok(false);
    }
    discover()
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    measured_index_sharded_scope_rule(permit_segment, recorded_shard, preferred, discovered, allowed)
))]
pub fn measured_index_sharded_scope(
    permit_segment: Option<u8>,
    recorded_shard: Option<u8>,
    preferred: u8,
    discovered: bool,
) -> bool {
    permit_segment.is_some() && measured_index_shard_identity(recorded_shard, preferred) && discovered
}

#[cfg_attr(verus_keep_ghost, verus_spec(belongs => ensures
    measured_index_hour_belongs_rule(day, hour, belongs)
))]
pub fn measured_index_hour_belongs(day: u64, hour: Option<u64>) -> bool {
    match hour {
        Some(hour) => hour / 24 == day,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    measured_index_permit_usage_rule(directory, rows, retained, matches)
))]
pub fn measured_index_permit_usage(
    directory: bool,
    rows: &[(u8, usize)],
    retained: &[(u8, usize)],
) -> bool {
    if directory == rows.is_empty() || rows.len() != retained.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(),
            rows.len() == retained.len(),
            directory == (rows.len() != 0),
            forall |i: int| 0 <= i < index ==> rows@[i] == retained@[i],
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let (row_segment, row_used) = rows[index];
        let (retained_segment, retained_used) = retained[index];
        if row_segment != retained_segment || row_used != retained_used {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedOriginalRead {
    Corrupt,
    Empty,
    Read,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    measured_index_original_read_rule(remaining, verified, plan)
))]
pub fn measured_index_original_read(remaining: usize, verified: usize) -> IndexedOriginalRead {
    if remaining != 0 {
        IndexedOriginalRead::Corrupt
    } else if verified == 0 {
        IndexedOriginalRead::Empty
    } else {
        IndexedOriginalRead::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
    measured_index_discovery_rule(entries, first_unknown, complete)
))]
pub fn measured_index_discovery(entries: usize, first_unknown: Option<&str>) -> bool {
    entries != 0 && first_unknown.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedAnchorRead {
    Retained,
    ReadBucket,
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    measured_index_anchor_read_rule(retained, after_bucket, plan)
))]
pub fn measured_index_anchor_read(retained: bool, after_bucket: bool) -> IndexedAnchorRead {
    if retained {
        IndexedAnchorRead::Retained
    } else if after_bucket {
        IndexedAnchorRead::Corrupt
    } else {
        IndexedAnchorRead::ReadBucket
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(unique => ensures
    measured_index_first_occurrence_rule(previous, unique)
))]
pub fn measured_index_first_occurrence<T>(previous: Option<&T>) -> bool {
    previous.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(day => ensures
    measured_index_parent_day_rule(hour, day)
))]
pub fn measured_index_parent_day(hour: u64) -> u64 {
    hour / 24
}

#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures
    measured_index_manifest_slot_rule(retained, maximum, available)
))]
pub fn measured_index_manifest_slot(retained: usize, maximum: usize) -> bool {
    retained != maximum
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires entries != limit ==> measured_index_single_answer_ready(insert),
    ensures measured_index_manifest_registration_rule(entries, limit, insert, accepted)
))]
pub fn measured_index_manifest_registration<T, Insert: FnOnce() -> Option<T>>(
    entries: usize,
    limit: usize,
    insert: Insert,
) -> bool {
    measured_index_manifest_slot(entries, limit) && measured_index_first_occurrence(insert().as_ref())
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
    measured_index_manifest_set_rule(first_missing, complete)
))]
pub fn measured_index_manifest_set(first_missing: Option<&str>) -> bool {
    first_missing.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    measured_index_required_permit_rule(retained, selected)
))]
pub fn measured_index_required_permit(retained: Option<u8>) -> Result<u8, ()> {
    match retained {
        Some(segment) => Ok(segment),
        None => Err(()),
    }
}
