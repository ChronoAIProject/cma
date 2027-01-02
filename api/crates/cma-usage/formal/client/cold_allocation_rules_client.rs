use cma_usage::{cold_allocation_rules::*, sandbox_metrics::Range};
use vstd::prelude::*;

verus! {

pub fn cold_preparation_refuses_before_declining() {
    let within_day = Range { from: 100, to: 86_500 };
    let longer = Range { from: 100, to: 86_501 };
    let too_long = Range { from: 100, to: 2_592_101 };
    let over_signed = Range { from: i64::MAX as u64, to: i64::MAX as u64 + 1 };
    let at_one_day = cold_allocation_admission(200, within_day);
    let accepted = cold_allocation_admission(200, longer);
    let empty = cold_allocation_admission(0, longer);
    let too_many = cold_allocation_admission(201, within_day);
    let empty_too_long = cold_allocation_admission(0, too_long);
    let empty_too_large = cold_allocation_admission(0, over_signed);
    assert(at_one_day is Decline && accepted is Prepare && empty is Decline // checks cold_allocation_admission_rule as cold_allocation_admission with cold_allocation_rules::cold_preparation_refuses_before_declining in cold_allocation_boundary::cold_allocation_rule_distinguishes_decline_from_busy
        && too_many is Busy && empty_too_long is Busy && empty_too_large is Busy);
}

pub fn cold_day_stops_at_midnight_or_the_requested_end() {
    let first = cold_allocation_slice_end(86_399, 172_801);
    let whole = cold_allocation_slice_end(86_400, 172_801);
    let last = cold_allocation_slice_end(172_800, 172_801);
    assert(first == 86_400 && whole == 172_800 && last == 172_801); // checks cold_allocation_slice_end_rule as cold_allocation_slice_end with cold_allocation_rules::cold_day_stops_at_midnight_or_the_requested_end in cold_allocation_boundary::cold_allocation_rules_preserve_utc_slices_and_zero_second_markers
}

pub fn cold_day_slices_cover_the_entire_requested_interval() {
    let slices = cold_allocation_slices(Range { from: 86_399, to: 172_801 });
    let empty = cold_allocation_slices(Range { from: 0, to: 0 });
    assert(slices@.len() > 0 && slices@[0].from == 86_399 && slices@.last().to == 172_801); // checks cold_allocation_slices_rule as cold_allocation_slices with cold_allocation_rules::cold_day_slices_cover_the_entire_requested_interval in cold_allocation_boundary::cold_allocation_rules_preserve_utc_slices_and_zero_second_markers
    assert(empty@.len() == 0) by {
        if empty@.len() > 0 {
            assert(empty@[0].from == 0 && empty@[0].from < empty@[0].to <= 0);
        }
    }
}

pub fn cold_day_keys_are_signed_utc_start_times() {
    let first = cold_allocation_day(86_399);
    let next = cold_allocation_day(86_400);
    let later = cold_allocation_day(86_401);
    assert(first == 0 && next == 86_400 && later == next); // checks cold_allocation_day_rule as cold_allocation_day with cold_allocation_rules::cold_day_keys_are_signed_utc_start_times in cold_allocation_boundary::cold_allocation_rules_preserve_utc_slices_and_zero_second_markers
}

pub fn cold_events_keep_exact_start_markers_only() {
    let slice = Range { from: 100, to: 200 };
    let starts_here = cold_allocation_event(100, 100, slice);
    let crosses = cold_allocation_event(99, 201, slice);
    let ends_here = cold_allocation_event(99, 100, slice);
    let at_end = cold_allocation_event(200, 200, slice);
    assert(starts_here && crosses && !ends_here && !at_end); // checks cold_allocation_event_rule as cold_allocation_event with cold_allocation_rules::cold_events_keep_exact_start_markers_only in cold_allocation_boundary::cold_allocation_rules_preserve_utc_slices_and_zero_second_markers
}

pub fn cold_output_preserves_inclusive_distinct_caps_and_saturation() {
    let count = cold_allocation_output(ColdAllocationOutput::Expectations, 99_999, 1);
    let count_excess = cold_allocation_output(ColdAllocationOutput::Expectations, 100_000, 1);
    let bytes = cold_allocation_output(ColdAllocationOutput::Bytes, 67_108_863, 1);
    let bytes_excess = cold_allocation_output(ColdAllocationOutput::Bytes, 67_108_864, 1);
    let saturated = cold_allocation_output(ColdAllocationOutput::Bytes, usize::MAX, 1);
    assert(count == (100_000usize, true) && count_excess == (100_001usize, false) // checks cold_allocation_output_rule as cold_allocation_output with cold_allocation_rules::cold_output_preserves_inclusive_distinct_caps_and_saturation in cold_allocation_boundary::cold_allocation_output_caps_do_not_wrap
        && bytes == (67_108_864usize, true) && bytes_excess == (67_108_865usize, false)
        && saturated == (usize::MAX, false));
}

pub fn cold_cache_outcome_identifies_the_exact_existing_coverage() {
    let empty = cold_allocation_cache_outcome(0, 0, 0);
    let full = cold_allocation_cache_outcome(9, 3, 3);
    let partial = cold_allocation_cache_outcome(8, 3, 3);
    let over = cold_allocation_cache_outcome(10, 3, 3);
    assert(empty is Prepared && full is Reused && partial is Repaired && over is Repaired); // checks cold_allocation_cache_outcome_rule as cold_allocation_cache_outcome with cold_allocation_rules::cold_cache_outcome_identifies_the_exact_existing_coverage in cold_allocation_boundary::cold_cache_rules_publish_only_missing_prepared_pairs
}

pub fn cold_group_is_needed_exactly_when_a_pair_is_missing() {
    let full = cold_allocation_group_missing(&[true, true]);
    let mixed = cold_allocation_group_missing(&[true, false]);
    let missing = cold_allocation_group_missing(&[false, false]);
    let empty = cold_allocation_group_missing(&[]);
    assert(!full && mixed && missing && !empty); // checks cold_allocation_group_missing_rule as cold_allocation_group_missing with cold_allocation_rules::cold_group_is_needed_exactly_when_a_pair_is_missing in cold_allocation_boundary::cold_cache_rules_publish_only_missing_prepared_pairs
}

pub fn cold_cache_writes_keep_retained_rows_and_publish_the_original_projection() {
    let kept = cold_allocation_cache_write(Some(42u64), Some(13u64));
    let missing = cold_allocation_cache_write(None::<u64>, None::<u64>);
    let write = cold_allocation_cache_write(None::<u64>, Some(13u64));
    assert(kept is Keep && missing is Missing // checks cold_allocation_cache_write_rule as cold_allocation_cache_write with cold_allocation_rules::cold_cache_writes_keep_retained_rows_and_publish_the_original_projection in cold_allocation_boundary::cold_cache_rules_publish_only_missing_prepared_pairs
        && (write matches ColdAllocationCacheWrite::Publish(projection) && projection == 13));
}

}
