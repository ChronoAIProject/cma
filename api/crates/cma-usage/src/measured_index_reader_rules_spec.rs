use crate::usage_outbox_rules::text_value;

verus! {
#[verifier::prophetic]
pub open spec fn measured_index_single_answer<Answer, Callback: FnOnce() -> Answer>(
    callback: Callback, answer: Answer,
) -> bool {
    &&& callback.ensures((), answer)
    &&& forall |other: Answer| #[trigger] callback.ensures((), other) ==> other == answer
}

#[verifier::prophetic]
pub open spec fn measured_index_single_answer_ready<Answer, Callback: FnOnce() -> Answer>(
    callback: Callback,
) -> bool {
    &&& callback.requires(())
    &&& exists |answer: Answer| #[trigger] measured_index_single_answer(callback, answer)
}

pub open spec fn measured_index_support_window_rule(
    from: u64, to: u64, cutoff: u64, support: u64, window: (u64, u64),
) -> bool {
    let earliest = from as int - support as int;
    let latest = to as int + support as int;
    &&& window.0 as int == if earliest < 0 { 0 } else { earliest }
    &&& window.1 as int == if latest > cutoff as int { cutoff as int } else { latest }
}

pub open spec fn measured_index_read_span_rule(from: u64, to: u64, max: u64, allowed: bool) -> bool {
    allowed == (from <= to && to as int - from as int <= max as int)
}

pub open spec fn measured_index_count_read_rule(
    current: usize, added: usize, max: usize, result: &IndexedReadCount,
) -> bool {
    let total = current as int + added as int;
    &&& (result.counted.is_some() == (total <= usize::MAX as int))
    &&& (result.counted.is_some() ==> result.counted.unwrap() as int == total)
    &&& (result.within_limit == (total <= max as int))
}

pub open spec fn measured_index_same_bucket_rule(
    expected: IndexedBucketCoordinate<'_>, observed: IndexedBucketCoordinate<'_>, same: bool,
) -> bool {
    same == (expected.generation == observed.generation
        && expected.hour == observed.hour && expected.series@ == observed.series@)
}

#[verifier::prophetic]
pub open spec fn measured_index_reconciled_source_rule<Compare: FnOnce() -> bool>(
    retained_id: &str, expected_id: &str, compare: Compare, same: bool,
) -> bool {
    if retained_id@ == expected_id@ {
        measured_index_single_answer(compare, same)
    } else {
        !same
    }
}

pub open spec fn measured_index_same_leaf_rule(retained: Option<&str>, observed: &str, same: bool) -> bool {
    same == (text_value(retained) == Some(observed@))
}

#[verifier::prophetic]
pub open spec fn measured_index_verified_projection_rule<
    E, Leaf: FnOnce() -> Result<bool, E>, Scope: FnOnce() -> Result<bool, E>,
>(
    requested: IndexedBucketCoordinate<'_>, observed: IndexedBucketCoordinate<'_>,
    leaf: Leaf, scope: Scope, result: Result<bool, E>,
) -> bool {
    if !measured_index_same_bucket_rule(requested, observed, true) {
        result == Ok(false)
    } else {
        exists |checked: Result<bool, E>| #[trigger] measured_index_single_answer(leaf, checked)
            && match checked {
                Ok(true) => measured_index_single_answer(scope, result),
                Ok(false) => result == Ok(false),
                Err(error) => result == Err(error),
            }
    }
}

pub open spec fn measured_index_bucket_probe_rule(
    leaves: usize, max: usize, limit: Option<i64>,
) -> bool {
    &&& (limit.is_some() == (leaves <= max && leaves as int + 1 <= i64::MAX as int))
    &&& (limit.is_some() ==> limit.unwrap() as int == leaves as int + 1)
}

pub open spec fn measured_index_inclusive_time_rule(
    start: u64, end: u64, timestamp: u64, covered: bool,
) -> bool {
    covered == (start <= timestamp <= end)
}

pub open spec fn measured_index_source_count_rule(
    projections: usize, originals: usize, complete: bool,
) -> bool {
    complete == (projections as nat == originals as nat)
}

pub open spec fn measured_index_shard_identity_rule(
    expected: Option<u8>, observed: u8, same: bool,
) -> bool {
    same == (expected == Some(observed))
}

#[verifier::prophetic]
pub open spec fn measured_index_legacy_scope_rule<E, Discover: FnOnce() -> Result<bool, E>>(
    permit_segment: Option<u8>, discover: Discover, allowed: Result<bool, E>,
) -> bool {
    if permit_segment.is_some() {
        allowed == Ok(false)
    } else {
        measured_index_single_answer(discover, allowed)
    }
}

pub open spec fn measured_index_sharded_scope_rule(
    permit_segment: Option<u8>, recorded_shard: Option<u8>, preferred: u8,
    discovered: bool, allowed: bool,
) -> bool {
    allowed == (permit_segment != None && recorded_shard == Some(preferred) && discovered)
}

pub open spec fn measured_index_hour_belongs_rule(
    day: u64, hour: Option<u64>, belongs: bool,
) -> bool {
    belongs == (hour.is_some() && 24 * day as int <= (hour.unwrap() as int) < 24 * (day as int + 1))
}

pub open spec fn measured_index_permit_usage_rule(
    directory: bool, rows: &[(u8, usize)], retained: &[(u8, usize)], matches: bool,
) -> bool {
    matches == (directory == (rows@.len() > 0) && (rows@ =~= retained@))
}

pub open spec fn measured_index_original_read_rule(
    remaining: usize, verified: usize, plan: IndexedOriginalRead,
) -> bool {
    &&& ((plan is Corrupt) == (remaining != 0))
    &&& ((plan is Empty) == (remaining == 0 && verified == 0))
    &&& ((plan is Read) == (remaining == 0 && verified > 0))
}

pub open spec fn measured_index_discovery_rule(
    entries: usize, first_unknown: Option<&str>, complete: bool,
) -> bool {
    complete == (entries > 0 && first_unknown.is_none())
}

pub open spec fn measured_index_anchor_read_rule(
    retained: bool, after_bucket: bool, plan: IndexedAnchorRead,
) -> bool {
    &&& ((plan is Retained) == retained)
    &&& ((plan is ReadBucket) == (!retained && !after_bucket))
    &&& ((plan is Corrupt) == (!retained && after_bucket))
}

pub open spec fn measured_index_first_occurrence_rule<T>(
    previous: Option<&T>, unique: bool,
) -> bool {
    unique == (previous is None)
}

pub open spec fn measured_index_parent_day_rule(hour: u64, day: u64) -> bool {
    24 * day as int <= (hour as int) < 24 * (day as int + 1)
}

pub open spec fn measured_index_manifest_slot_rule(
    retained: usize, maximum: usize, available: bool,
) -> bool {
    available == (retained != maximum)
}

#[verifier::prophetic]
pub open spec fn measured_index_manifest_registration_rule<T, Insert: FnOnce() -> Option<T>>(
    entries: usize, limit: usize, insert: Insert, accepted: bool,
) -> bool {
    if entries == limit {
        !accepted
    } else {
        exists |previous: Option<T>| #[trigger] measured_index_single_answer(insert, previous)
            && accepted == previous.is_none()
    }
}

pub open spec fn measured_index_manifest_set_rule(first_missing: Option<&str>, complete: bool) -> bool {
    complete == (first_missing == None)
}

pub open spec fn measured_index_required_permit_rule(
    retained: Option<u8>, selected: Result<u8, ()>,
) -> bool {
    &&& (retained.is_none() ==> selected == Err(()))
    &&& (retained.is_some() ==> selected == Ok(retained.unwrap()))
}
}
