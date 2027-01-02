use cma_usage::{allocation_bucket_read_rules::*, sandbox_metrics::Range, sandbox_metrics::MetricsError};
use vstd::prelude::*;

verus! {

pub fn client_direct_read(requested: Range, retained: Range, continuity: bool) {
    let direct = bucket_direct_read(requested, retained, continuity);
    assert(direct ==> requested.from == retained.from && requested.to == retained.to && continuity);
    assert(requested.from == retained.from && requested.to == retained.to && continuity ==> direct);
}

pub fn client_direct_read_boundaries() {
    let requested = Range { from: 86_393, to: 86_400 };
    let exact = bucket_direct_read(requested, requested, true);
    let earlier = bucket_direct_read(requested, Range { from: 86_392, to: 86_400 }, true);
    let longer = bucket_direct_read(requested, Range { from: 86_393, to: 86_401 }, true);
    let unlinked = bucket_direct_read(requested, requested, false);
    assert(exact && !earlier && !longer && !unlinked); // checks bucket_direct_read_rule as bucket_direct_read with allocation_bucket_read_client::client_direct_read_boundaries in allocation_bucket_range_boundary::direct_slice_stops_at_midnight_and_requires_continuity
}

}

verus! {

pub fn read_admission_keeps_the_disabled_error() {
    let enabled = bucket_read_admission(true);
    let disabled = bucket_read_admission(false);
    assert(enabled == Ok(()) && disabled == Err(MetricsError::ViewDisabled)); // checks bucket_read_admission_rule as bucket_read_admission with allocation_bucket_read_client::read_admission_keeps_the_disabled_error in allocation_bucket_range_boundary::selects_only_the_original_read_paths
}

pub fn cold_read_only_after_an_empty_page(count: usize) {
    let observed = bucket_cold_read(count);
    let empty = bucket_cold_read(0);
    let populated = bucket_cold_read(1);
    assert(observed == (count == 0) && empty && !populated); // checks bucket_cold_read_rule as bucket_cold_read with allocation_bucket_read_client::cold_read_only_after_an_empty_page in allocation_bucket_range_boundary::selects_only_the_original_read_paths
}

pub fn followup_only_for_pending_members(count: usize) {
    let observed = bucket_followup_read(count);
    let empty = bucket_followup_read(0);
    let populated = bucket_followup_read(1);
    assert(observed == (count > 0) && !empty && populated); // checks bucket_followup_read_rule as bucket_followup_read with allocation_bucket_read_client::followup_only_for_pending_members in allocation_bucket_range_boundary::selects_only_the_original_read_paths
}

pub fn cuts_at_the_first_midnight_or_the_requested_end() {
    let (first_day, first) = bucket_read_slice(86_398, 86_405);
    let (second_day, second) = bucket_read_slice(86_400, 86_405);
    assert(first_day == 0 && first.from == 86_398 && first.to == 86_400 // checks bucket_read_slice_rule as bucket_read_slice with allocation_bucket_read_client::cuts_at_the_first_midnight_or_the_requested_end in allocation_bucket_range_boundary::direct_slice_stops_at_midnight_and_requires_continuity
        && second_day == 86_400 && second.from == 86_400 && second.to == 86_405);
}

pub fn delta_seek_keeps_identity_and_both_bounds(id: &str, start: u64, end: u64) {
    let actual = bucket_delta_request(id, end, Some(start));
    let absent = bucket_delta_request(id, end, None);
    let literal = bucket_delta_request("fixture", 13, Some(11));
    assert(actual matches Some(delta) && delta.sandbox_id@ == id@
        && delta.after_revision == start && delta.through_revision == end);
    assert(absent.is_none());
    assert(literal matches Some(delta) && delta.sandbox_id@ == "fixture"@ // checks bucket_delta_request_rule as bucket_delta_request with allocation_bucket_read_client::delta_seek_keeps_identity_and_both_bounds in allocation_bucket_range_boundary::appended_read_retains_source_and_exact_revision_interval
        && delta.after_revision == 11 && delta.through_revision == 13);
}

}

verus! {

pub fn source_refusal_and_no_reuse_win_over_exact_cache() {
    let requested = Range { from: 10, to: 20 };
    let shorter = Range { from: 10, to: 19 };
    let refused = bucket_projection_source(Err(MetricsError::Unavailable), requested, requested, true);
    let seek = bucket_projection_source(Ok(false), requested, requested, true);
    let direct = bucket_projection_source(Ok(true), requested, requested, true);
    let boundary = bucket_projection_source(Ok(true), requested, shorter, true);
    let no_chain = bucket_projection_source(Ok(true), requested, requested, false);
    assert(refused == Err(MetricsError::Unavailable) && seek == Ok(BucketProjectionSource::Seek) // checks bucket_projection_source_rule as bucket_projection_source with allocation_bucket_read_client::source_refusal_and_no_reuse_win_over_exact_cache in allocation_bucket_range_boundary::source_refusal_wins_and_an_inexact_slice_uses_boundary_replay
        && direct == Ok(BucketProjectionSource::Direct) && boundary == Ok(BucketProjectionSource::Boundary)
        && no_chain == Ok(BucketProjectionSource::Boundary));
}

}
