use cma_core_store::agent_log_storage::read_plan::{
    agent_point, captured_points, legacy_point, legacy_scan, outside_range, presence, preview,
    segment_rows, source_key,
};
use vstd::prelude::*;

verus! {

pub fn exact_agent_identity_and_snapshot(id: &str) {
    let current = agent_point(id, false);
    let captured = agent_point("agent-a", true);
    let ghost exact = current.identity.0@ == "_id"@ && current.identity.1@ == id@ && !current.snapshot
        && captured.identity.1@ == "agent-a"@ && captured.snapshot;
    assert(exact); // checks agent_log_point_query with agent_log_read_plan_client::exact_agent_identity_and_snapshot in agent_log_strand_c::agent_log_read_plans_keep_exact_point_and_snapshot_inputs
}

pub fn legacy_filter_and_optional_id_projection() {
    let full = legacy_point(8u32, false, true);
    let projected = legacy_point(9u32, true, false);
    let ghost exact = full.filter == 8 && full.projection.is_none() && full.snapshot
        && projected.filter == 9 && !projected.snapshot
        && (projected.projection matches Some((field, flag)) && field@ == "_id"@ && flag == 1);
    assert(exact); // checks agent_log_legacy_point_query with agent_log_read_plan_client::legacy_filter_and_optional_id_projection in agent_log_strand_c::agent_log_read_plans_keep_exact_point_and_snapshot_inputs
}

pub fn presence_uses_a_bounded_positive_witness() {
    let current = presence(false);
    let captured = presence(true);
    let ghost exact = current.collation_locale@ == "simple"@ && current.omit.0@ == "_id"@ && current.omit.1 == 0
        && current.witness.0@ == "found"@ && current.witness.1@ == "$literal"@ && current.witness.2
        && current.timeout_seconds == 5 && !current.snapshot && captured.snapshot;
    assert(exact); // checks agent_log_presence_query with agent_log_read_plan_client::presence_uses_a_bounded_positive_witness in agent_log_strand_c::agent_log_read_plans_keep_witness_order_bounds_and_optional_options
}

pub fn capture_reads_one_extra_point_in_sequence_order() {
    let captured = captured_points(2u8, true);
    let current = captured_points(3u8, false);
    let ghost exact = captured.filter == 2 && captured.sort.0@ == "seq"@ && captured.sort.1 == 1
        && captured.limit == 33 && captured.batch == Some(32u32) && captured.snapshot
        && current.filter == 3 && !current.snapshot;
    assert(exact); // checks agent_log_captured_points_query with agent_log_read_plan_client::capture_reads_one_extra_point_in_sequence_order in agent_log_strand_c::agent_log_read_plans_keep_witness_order_bounds_and_optional_options
}

pub fn preview_preserves_observed_options_in_a_snapshot() {
    let full = preview(4u8, 2u16, Some(8i32), 17, Some(9i64));
    let first = preview(5u8, 3u16, None::<i32>, 0, None::<i64>);
    let ghost exact = full.filter == 4 && full.projection == 2 && full.sort == Some(8i32)
        && full.hint == Some(9i64) && full.skip == Some(17u64) && full.snapshot
        && first.sort.is_none() && first.hint.is_none() && first.skip.is_none() && first.snapshot;
    assert(exact); // checks agent_log_preview_query with agent_log_read_plan_client::preview_preserves_observed_options_in_a_snapshot in agent_log_strand_c::agent_log_read_plans_keep_witness_order_bounds_and_optional_options
}

pub fn complete_legacy_scan_keeps_supplied_limit_and_batch(id: &str) {
    let captured = legacy_scan(id, 49, Some(16), true);
    let current = legacy_scan("agent-a", -23, None, false);
    let ghost exact = captured.filter.0@ == "agent_id"@ && captured.filter.1@ == id@
        && captured.sort.0@ == "seq"@ && captured.sort.1 == 1
        && captured.limit == 49 && captured.batch == Some(16u32) && captured.snapshot
        && current.limit == -23 && current.batch.is_none() && !current.snapshot;
    assert(exact); // checks agent_log_legacy_scan_query with agent_log_read_plan_client::complete_legacy_scan_keeps_supplied_limit_and_batch in agent_log_strand_c::agent_log_read_plans_keep_witness_order_bounds_and_optional_options
}

pub fn segment_source_keeps_inclusive_bounds_and_extra_witness(id: &str) {
    let point = segment_rows(id, 7, 7, true);
    let ghost exact = point.identity.0@ == "agent_id"@ && point.identity.1@ == id@
        && point.sequence@ == "seq"@ && point.lower.0@ == "$gte"@ && point.lower.1 == 7
        && point.upper.0@ == "$lte"@ && point.upper.1 == 7 && point.sort == 1
        && point.index@ == "agent_log_sequence"@ && point.limit == 10_129
        && point.batch == 64 && point.snapshot;
    assert(exact); // checks agent_log_segment_rows_query with agent_log_read_plan_client::segment_source_keeps_inclusive_bounds_and_extra_witness in agent_log_strand_c::agent_log_range_plans_keep_inclusive_and_outside_bounds
}

pub fn simple_key_interval_has_one_nul_suffix(id: &str, index: &str) {
    let key = source_key(id, index, false);
    let ghost exact = key.field@ == "agent_id"@ && key.id@ == id@ && key.suffix@ == "\0"@
        && key.index@ == index@ && !key.presence.snapshot;
    assert(exact); // checks agent_log_source_key_query with agent_log_read_plan_client::simple_key_interval_has_one_nul_suffix in agent_log_strand_c::agent_log_range_plans_keep_inclusive_and_outside_bounds
}

pub fn outside_domain_alternatives_are_strict(id: &str) {
    let empty = outside_range(id, 0, true);
    let populated = outside_range("agent-a", 9, false);
    let ghost exact = empty.identity.0@ == "agent_id"@ && empty.identity.1@ == id@
        && empty.sequence@ == "seq"@ && empty.either@ == "$or"@
        && empty.below.0@ == "$lt"@ && empty.below.1 == 1
        && empty.above.0@ == "$gt"@ && empty.above.1 == 0
        && empty.index@ == "agent_log_sequence"@ && empty.presence.snapshot
        && populated.above.1 == 9 && !populated.presence.snapshot;
    assert(exact); // checks agent_log_outside_range_query with agent_log_read_plan_client::outside_domain_alternatives_are_strict in agent_log_strand_c::agent_log_range_plans_keep_inclusive_and_outside_bounds
}

}
