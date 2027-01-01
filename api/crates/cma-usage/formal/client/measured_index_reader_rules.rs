use cma_usage::measured_index_reader_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_support_window() {
    let clipped = measured_index_support_window(4, u64::MAX - 1, 19, 7);
    let interior = measured_index_support_window(15, 30, 80, 7);
    assert(clipped == (0u64, 19u64) && interior == (8u64, 37u64)); // checks measured_index_support_window_rule as measured_index_support_window with measured_index_reader_rules::check_support_window in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
}

pub fn check_read_span() {
    let aligned = measured_index_read_span(7, 27, 20);
    let reverse = measured_index_read_span(27, 7, 20);
    let over = measured_index_read_span(7, 28, 20);
    assert(aligned && !reverse && !over); // checks measured_index_read_span_rule as measured_index_read_span with measured_index_reader_rules::check_read_span in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
}

pub fn check_count_read() {
    let exact = measured_index_count_read(17, 3, 20);
    let over = measured_index_count_read(17, 4, 20);
    let overflow = measured_index_count_read(usize::MAX, 1, usize::MAX);
    assert(exact.counted == Some(20usize) && exact.within_limit // checks measured_index_count_read_rule as measured_index_count_read with measured_index_reader_rules::check_count_read in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
        && over.counted == Some(21usize) && !over.within_limit
        && overflow.counted.is_none() && !overflow.within_limit);
}

pub fn check_same_bucket() {
    let same = measured_index_same_bucket(
        IndexedBucketCoordinate { generation: 2, hour: 7, series: "series-a" },
        IndexedBucketCoordinate { generation: 2, hour: 7, series: "series-a" },
    );
    let other = measured_index_same_bucket(
        IndexedBucketCoordinate { generation: 2, hour: 7, series: "series-a" },
        IndexedBucketCoordinate { generation: 2, hour: 7, series: "series-b" },
    );
    proof {
        reveal_strlit("series-a");
        reveal_strlit("series-b");
    }
    assert(same && !other); // checks measured_index_same_bucket_rule as measured_index_same_bucket with measured_index_reader_rules::check_same_bucket in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_reconciled_source() {
    let same_answer = || -> (equal: bool)
        ensures equal
        { true };
    assert(measured_index_single_answer(same_answer, true));
    let same = measured_index_reconciled_source("row-1", "row-1", same_answer);
    let different_answer = || -> (equal: bool)
        ensures !equal
        { false };
    assert(measured_index_single_answer(different_answer, false));
    let different = measured_index_reconciled_source("row-1", "row-1", different_answer);
    let other = measured_index_reconciled_source("row-1", "row-2", || -> (equal: bool)
        requires false
        ensures equal
        { true });
    proof {
        reveal_strlit("row-1");
        reveal_strlit("row-2");
    }
    assert(same && !different && !other); // checks measured_index_reconciled_source_rule as measured_index_reconciled_source with measured_index_reader_rules::check_reconciled_source in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_same_leaf() {
    let same = measured_index_same_leaf(Some("leaf-a"), "leaf-a");
    let other = measured_index_same_leaf(Some("leaf-b"), "leaf-a");
    let absent = measured_index_same_leaf(None, "leaf-a");
    proof {
        reveal_strlit("leaf-a");
        reveal_strlit("leaf-b");
    }
    assert(same && !other && !absent); // checks measured_index_same_leaf_rule as measured_index_same_leaf with measured_index_reader_rules::check_same_leaf in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_verified_projection() {
    let wanted = IndexedBucketCoordinate { generation: 3, hour: 9, series: "series-a" };
    let other = IndexedBucketCoordinate { generation: 4, hour: 9, series: "series-a" };
    let misplaced = measured_index_verified_projection(
        wanted, other,
        || -> (leaf: Result<bool, u8>) requires false ensures leaf == Ok(true) { Ok(true) },
        || -> (scope: Result<bool, u8>) requires false ensures scope == Ok(true) { Ok(true) },
    );
    let wrong_leaf_check_leaf = || -> (leaf: Result<bool, u8>)
        ensures leaf == Ok(false)
        { Ok(false) };
    assert(measured_index_single_answer(wrong_leaf_check_leaf, Ok(false)));
    let wrong_leaf = measured_index_verified_projection(
        wanted, wanted,
        wrong_leaf_check_leaf,
        || -> (scope: Result<bool, u8>) requires false ensures scope == Ok(true) { Ok(true) },
    );
    let decoding_error_check_leaf = || -> (leaf: Result<bool, u8>)
        ensures leaf == Err(3)
        { Err(3) };
    assert(measured_index_single_answer(decoding_error_check_leaf, Err(3)));
    let decoding_error = measured_index_verified_projection(
        wanted, wanted,
        decoding_error_check_leaf,
        || -> (scope: Result<bool, u8>) requires false ensures scope == Ok(true) { Ok(true) },
    );
    let wrong_scope_check_leaf = || -> (leaf: Result<bool, u8>)
        ensures leaf == Ok(true)
        { Ok(true) };
    assert(measured_index_single_answer(wrong_scope_check_leaf, Ok(true)));
    let wrong_scope_check_scope = || -> (scope: Result<bool, u8>)
        ensures scope == Ok(false)
        { Ok(false) };
    assert(measured_index_single_answer(wrong_scope_check_scope, Ok(false)));
    let wrong_scope = measured_index_verified_projection(
        wanted, wanted,
        wrong_scope_check_leaf,
        wrong_scope_check_scope,
    );
    let admitted_check_leaf = || -> (leaf: Result<bool, u8>)
        ensures leaf == Ok(true)
        { Ok(true) };
    assert(measured_index_single_answer(admitted_check_leaf, Ok(true)));
    let admitted_check_scope = || -> (scope: Result<bool, u8>)
        ensures scope == Ok(true)
        { Ok(true) };
    assert(measured_index_single_answer(admitted_check_scope, Ok(true)));
    let admitted = measured_index_verified_projection(
        wanted, wanted,
        admitted_check_leaf,
        admitted_check_scope,
    );
    assert(misplaced == Ok(false) && wrong_leaf == Ok(false) && decoding_error == Err(3) // checks measured_index_verified_projection_rule as measured_index_verified_projection with measured_index_reader_rules::check_verified_projection in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
        && wrong_scope == Ok(false) && admitted == Ok(true));
}

pub fn check_bucket_probe() {
    let empty = measured_index_bucket_probe(0, 2048);
    let last = measured_index_bucket_probe(2048, 2048);
    let too_many = measured_index_bucket_probe(2049, 2048);
    assert(empty == Some(1i64) && last == Some(2049i64) && too_many.is_none()); // checks measured_index_bucket_probe_rule as measured_index_bucket_probe with measured_index_reader_rules::check_bucket_probe in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
}

pub fn check_inclusive_time() {
    let start = measured_index_inclusive_time(31, 37, 31);
    let end = measured_index_inclusive_time(31, 37, 37);
    let outside = measured_index_inclusive_time(31, 37, 38);
    assert(start && end && !outside); // checks measured_index_inclusive_time_rule as measured_index_inclusive_time with measured_index_reader_rules::check_inclusive_time in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
}

pub fn check_source_count() {
    let all = measured_index_source_count(2, 2);
    let missing = measured_index_source_count(2, 1);
    let extra = measured_index_source_count(2, 3);
    assert(all && !missing && !extra); // checks measured_index_source_count_rule as measured_index_source_count with measured_index_reader_rules::check_source_count in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
}

pub fn check_shard_identity() {
    let matched = measured_index_shard_identity(Some(3), 3);
    let wrong = measured_index_shard_identity(Some(3), 4);
    let missing = measured_index_shard_identity(None, 3);
    assert(matched && !wrong && !missing); // checks measured_index_shard_identity_rule as measured_index_shard_identity with measured_index_reader_rules::check_shard_identity in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_legacy_scope() {
    let allowed_answer = || -> (result: Result<bool, u8>)
        ensures result == Ok(true)
        { Ok(true) };
    assert(measured_index_single_answer(allowed_answer, Ok(true)));
    let allowed = measured_index_legacy_scope(None, allowed_answer);
    let sharded = measured_index_legacy_scope(Some(2), || -> (result: Result<bool, u8>)
        requires false
        ensures result == Err(9)
        { Err(9) });
    let absent_answer = || -> (result: Result<bool, u8>)
        ensures result == Ok(false)
        { Ok(false) };
    assert(measured_index_single_answer(absent_answer, Ok(false)));
    let absent = measured_index_legacy_scope(None, absent_answer);
    let corrupt_answer = || -> (result: Result<bool, u8>)
        ensures result == Err(5)
        { Err(5) };
    assert(measured_index_single_answer(corrupt_answer, Err(5)));
    let corrupt = measured_index_legacy_scope(None, corrupt_answer);
    assert(allowed == Ok(true) && sharded == Ok(false) && absent == Ok(false) && corrupt == Err(5)); // checks measured_index_legacy_scope_rule as measured_index_legacy_scope with measured_index_reader_rules::check_legacy_scope in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_sharded_scope() {
    let discovered = measured_index_sharded_scope(Some(7), Some(3), 3, true);
    let legacy = measured_index_sharded_scope(None, Some(3), 3, true);
    let misplaced = measured_index_sharded_scope(Some(7), Some(4), 3, true);
    let unknown = measured_index_sharded_scope(Some(7), Some(3), 3, false);
    assert(discovered && !legacy && !misplaced && !unknown); // checks measured_index_sharded_scope_rule as measured_index_sharded_scope with measured_index_reader_rules::check_sharded_scope in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_hour_belongs() {
    let first = measured_index_hour_belongs(17, Some(408));
    let last = measured_index_hour_belongs(17, Some(431));
    let other = measured_index_hour_belongs(17, Some(432));
    let bad = measured_index_hour_belongs(17, None);
    assert(first && last && !other && !bad); // checks measured_index_hour_belongs_rule as measured_index_hour_belongs with measured_index_reader_rules::check_hour_belongs in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_permit_usage() {
    let reconstructed = [(3u8, 4usize), (7, 1)];
    let lost = [(3u8, 4usize), (7, 2)];
    let correct = measured_index_permit_usage(true, &reconstructed, &reconstructed);
    let changed = measured_index_permit_usage(true, &reconstructed, &lost);
    let no_directory = measured_index_permit_usage(false, &reconstructed, &reconstructed);
    let empty = measured_index_permit_usage(false, &[], &[]);
    assert(correct && !changed && !no_directory && empty); // checks measured_index_permit_usage_rule as measured_index_permit_usage with measured_index_reader_rules::check_permit_usage in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_original_read() {
    let corrupt = measured_index_original_read(1, 3);
    let empty = measured_index_original_read(0, 0);
    let read = measured_index_original_read(0, 3);
    assert(corrupt is Corrupt && empty is Empty && read is Read); // checks measured_index_original_read_rule as measured_index_original_read with measured_index_reader_rules::check_original_read in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
}

pub fn check_discovery() {
    let complete = measured_index_discovery(2, None);
    let missing = measured_index_discovery(2, Some("absent-series"));
    let empty = measured_index_discovery(0, None);
    assert(complete && !missing && !empty); // checks measured_index_discovery_rule as measured_index_discovery with measured_index_reader_rules::check_discovery in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_anchor_read() {
    let found = measured_index_anchor_read(true, false);
    let after = measured_index_anchor_read(true, true);
    let seek = measured_index_anchor_read(false, false);
    let missing = measured_index_anchor_read(false, true);
    assert(found is Retained && after is Retained && seek is ReadBucket && missing is Corrupt); // checks measured_index_anchor_read_rule as measured_index_anchor_read with measured_index_reader_rules::check_anchor_read in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
}

pub fn check_first_occurrence() {
    let new = measured_index_first_occurrence::<u8>(None);
    let duplicate = measured_index_first_occurrence(Some(&3u8));
    assert(new && !duplicate); // checks measured_index_first_occurrence_rule as measured_index_first_occurrence with measured_index_reader_rules::check_first_occurrence in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_parent_day() {
    let first = measured_index_parent_day(408);
    let last = measured_index_parent_day(431);
    let next = measured_index_parent_day(432);
    assert(first == 17 && last == 17 && next == 18); // checks measured_index_parent_day_rule as measured_index_parent_day with measured_index_reader_rules::check_parent_day in measured_index_boundary::indexed_reader_preserves_bounds_and_original_query
}

pub fn check_manifest_slot() {
    let room = measured_index_manifest_slot(2047, 2048);
    let full = measured_index_manifest_slot(2048, 2048);
    assert(room && !full); // checks measured_index_manifest_slot_rule as measured_index_manifest_slot with measured_index_reader_rules::check_manifest_slot in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_manifest_registration() {
    let new_answer = || -> (previous: Option<u8>)
        ensures previous.is_none()
        { None };
    assert(measured_index_single_answer(new_answer, None));
    let new = measured_index_manifest_registration(4, 5, new_answer);
    let duplicate_answer = || -> (previous: Option<u8>)
        ensures previous == Some(7u8)
        { Some(7) };
    assert(measured_index_single_answer(duplicate_answer, Some(7)));
    let duplicate = measured_index_manifest_registration(4, 5, duplicate_answer);
    let full = measured_index_manifest_registration(5, 5, || -> (previous: Option<u8>)
        requires false
        ensures previous.is_none()
        { None });
    assert(new && !duplicate && !full); // checks measured_index_manifest_registration_rule as measured_index_manifest_registration with measured_index_reader_rules::check_manifest_registration in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_manifest_set() {
    let complete = measured_index_manifest_set(None);
    let missing = measured_index_manifest_set(Some("leaf-a"));
    assert(complete && !missing); // checks measured_index_manifest_set_rule as measured_index_manifest_set with measured_index_reader_rules::check_manifest_set in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}

pub fn check_required_permit() {
    let found = measured_index_required_permit(Some(3));
    let missing = measured_index_required_permit(None);
    assert(found == Ok(3u8) && missing == Err(())); // checks measured_index_required_permit_rule as measured_index_required_permit with measured_index_reader_rules::check_required_permit in measured_index_boundary::indexed_reader_refuses_mismatched_custody_and_permit_usage
}
}
