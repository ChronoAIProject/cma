use cma_core_store::agent_log_segments::source_keys::rules::*;
use vstd::prelude::*;

verus! {

pub fn index_accepts_only_empty_catalog(pending: usize) {
    let ready = source_index_ready(pending);
    let empty = source_index_ready(0);
    let pending_index = source_index_ready(1);
    assert(ready == (pending == 0) && empty && !pending_index); // checks source_index_ready_rule with source_keys_client::index_accepts_only_empty_catalog in agent_log_strand_c::source_key_routes_keep_cache_and_probe_precedence
}

pub fn index_plan_keeps_observed_handle(cache: u8, qualified: bool) {
    let plan = source_index_plan(Some((cache, qualified)));
    let absent = source_index_plan::<u8>(None);
    let cold = source_index_plan(Some((7u8, false)));
    let warm = source_index_plan(Some((9u8, true)));
    assert((if qualified { plan == SourceIndexPlan::Qualified(cache) } else { plan == SourceIndexPlan::Qualify(cache) }) && absent is Inspect && cold == SourceIndexPlan::Qualify(7u8) && warm == SourceIndexPlan::Qualified(9u8)); // checks source_index_plan_rule with source_keys_client::index_plan_keeps_observed_handle in agent_log_strand_c::source_key_routes_keep_cache_and_probe_precedence
}

pub fn command_error_refreshes_only_the_qualified_cache(cache: u8, command: bool) {
    let warm = source_index_refresh(SourceIndexPlan::Qualified(cache), command);
    let cold = source_index_refresh(SourceIndexPlan::Qualify(3u8), true);
    let absent = source_index_refresh::<u8>(SourceIndexPlan::Inspect, true);
    let command_error = source_index_refresh(SourceIndexPlan::Qualified(7u8), true);
    let other_error = source_index_refresh(SourceIndexPlan::Qualified(7u8), false);
    assert(warm == (if command { Some(cache) } else { None }) && cold is None && absent is None && command_error == Some(7u8) && other_error is None); // checks source_index_refresh_rule with source_keys_client::command_error_refreshes_only_the_qualified_cache in agent_log_strand_c::source_key_routes_keep_cache_and_probe_precedence
}

pub fn probe_charges_the_original_row_or_five_bytes(row: u8) {
    let document = source_probe_charge(Some(row));
    let sample = source_probe_charge(Some(9u8));
    let empty = source_probe_charge::<u8>(None);
    assert(document == SourceProbeCharge::Document(row) && sample == SourceProbeCharge::Document(9u8) && empty == SourceProbeCharge::Empty(5)); // checks source_probe_charge_rule with source_keys_client::probe_charges_the_original_row_or_five_bytes in agent_log_strand_c::source_key_routes_keep_cache_and_probe_precedence
}

pub fn present_outside_row_is_a_conflict(found: bool) {
    let result = source_outside(found);
    let outside = source_outside(true);
    let empty = source_outside(false);
    assert(result == (if found { Err(OutsideSourceRange) } else { Ok(()) }) && outside == Err(OutsideSourceRange) && empty == Ok(())); // checks source_outside_rule with source_keys_client::present_outside_row_is_a_conflict in agent_log_strand_c::source_key_routes_keep_cache_and_probe_precedence
}

pub fn malformed_row_precedes_both_outside_routes(prefetched: Option<bool>) {
    let malformed = source_range_plan(true, prefetched);
    let clear = source_range_plan(false, Some(false));
    let refused = source_range_plan(false, Some(true));
    let read = source_range_plan(false, None);
    assert(malformed is Malformed && clear == SourceRangePlan::Prefetched(false) && refused == SourceRangePlan::Prefetched(true) && read is ReadOutside); // checks source_range_plan_rule with source_keys_client::malformed_row_precedes_both_outside_routes in agent_log_strand_c::source_key_routes_keep_cache_and_probe_precedence
}

}
