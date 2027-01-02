use cma_usage::{allocation_read_rules::*, sandbox_metrics::Range};
use vstd::prelude::*;

verus! {

pub fn cold_and_revision_reads_bind_their_own_limits() {
    let narrow = Range { from: 10, to: 11 };
    let inverted = Range { from: 11, to: 10 };
    let signed_excess = Range { from: i64::MAX as u64, to: i64::MAX as u64 + 1 };
    let full_cold_day_bound = Range { from: 5, to: 2_592_005 };
    let allowed = allocation_read_admission(AllocationReadPath::ColdRange, 8, full_cold_day_bound);
    let excess = allocation_read_admission(AllocationReadPath::ColdRange, 9, narrow);
    let signed = allocation_read_admission(AllocationReadPath::ColdRange, 1, signed_excess);
    let empty = allocation_read_admission(AllocationReadPath::RevisionSeek, 0, narrow);
    let inverted_empty = allocation_read_admission(AllocationReadPath::RevisionSeek, 0, inverted);
    let overlap = allocation_read_admission(AllocationReadPath::Overlap, 1, inverted);
    assert(allowed is Read && excess is Busy && signed is Busy && empty is Empty // checks allocation_read_admission_rule as allocation_read_admission with allocation_read_rules::cold_and_revision_reads_bind_their_own_limits in allocation_read_boundary::allocation_read_limits_preserve_overlaps_and_revision_bounds
        && inverted_empty is Busy && overlap is Read);
}

pub fn revision_seek_requires_a_signed_and_nonempty_open_closed_interval() {
    let accepted = allocation_revision_bounds(7, 8);
    let empty = allocation_revision_bounds(8, 8);
    let overflow = allocation_revision_bounds(8, i64::MAX as u64 + 1);
    let maximum = allocation_revision_bounds(i64::MAX as u64 - 1, i64::MAX as u64);
    let expected = (i64::MAX - 1, i64::MAX);
    assert(accepted == Some((7i64,8i64)) && empty.is_none() && overflow.is_none() // checks allocation_revision_bounds_rule as allocation_revision_bounds with allocation_read_rules::revision_seek_requires_a_signed_and_nonempty_open_closed_interval in allocation_read_boundary::allocation_read_limits_preserve_overlaps_and_revision_bounds
        && maximum == Some(expected));
}

pub fn timestamps_keep_the_original_signed_wire_bits() {
    let maximum = allocation_signed_time(i64::MAX as u64);
    let wrap = allocation_signed_time(i64::MAX as u64 + 1);
    let final_second = allocation_signed_time(u64::MAX);
    assert(maximum == i64::MAX && wrap == i64::MIN && final_second == -1); // checks allocation_signed_time_rule as allocation_signed_time with allocation_read_rules::timestamps_keep_the_original_signed_wire_bits in allocation_read_boundary::allocation_read_preserves_query_timestamps_and_sort_modes
}

pub fn only_revision_seeks_receive_mongo_revision_order() {
    let seek = allocation_revision_seek(AllocationReadPath::RevisionSeek);
    let slice = allocation_revision_seek(AllocationReadPath::SnapshotSlice);
    let cold = allocation_revision_seek(AllocationReadPath::ColdRange);
    assert(seek && !slice && !cold); // checks allocation_revision_seek_rule as allocation_revision_seek with allocation_read_rules::only_revision_seeks_receive_mongo_revision_order in allocation_read_boundary::allocation_read_preserves_query_timestamps_and_sort_modes
}

pub fn time_bounds_and_sort_choices_match_the_selected_read() {
    let time = Range { from: 10, to: 20 };
    let overlap = allocation_read_query(AllocationReadPath::Overlap, time);
    let slice = allocation_read_query(AllocationReadPath::SnapshotSlice, time);
    let delta = allocation_read_query(AllocationReadPath::RevisionSeek, time);
    let cold = allocation_read_query(AllocationReadPath::ColdRange, time);
    let signed = allocation_read_query(
        AllocationReadPath::Overlap, Range { from: u64::MAX, to: i64::MAX as u64 + 1 },
    );
    assert(overlap.from == 10 && overlap.to == 20 && !overlap.include_exact_start && !overlap.revision_seek // checks allocation_read_query_rule as allocation_read_query with allocation_read_rules::time_bounds_and_sort_choices_match_the_selected_read in allocation_read_boundary::allocation_read_preserves_query_timestamps_and_sort_modes
        && slice.include_exact_start && !slice.revision_seek && delta.include_exact_start && delta.revision_seek
        && cold.include_exact_start && !cold.revision_seek && signed.from == -1 && signed.to == i64::MIN);
}

pub fn byte_and_count_caps_are_inclusive_and_never_wrap() {
    let exact = allocation_event_batch_limit(99_999,67_108_863,1);
    let large = allocation_event_batch_limit(0,67_108_864,1);
    let saturated = allocation_event_batch_limit(usize::MAX,usize::MAX,1);
    assert(exact.admitted && exact.count == 100_000 && exact.bytes == 67_108_864 // checks allocation_event_batch_limit_rule as allocation_event_batch_limit with allocation_read_rules::byte_and_count_caps_are_inclusive_and_never_wrap in allocation_read_boundary::allocation_read_keeps_exact_batch_caps_and_saturates_on_overflow
        && !large.admitted && !saturated.admitted && saturated.count == usize::MAX
        && saturated.bytes == usize::MAX);
}

}
