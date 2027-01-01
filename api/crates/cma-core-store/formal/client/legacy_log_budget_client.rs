use cma_core_store::sandbox_storage::inactivity_log_budget::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_legacy_log_source(live: bool, captured: bool) {
    let needed = legacy_log_source(live, captured);
    let uncaptured = legacy_log_source(true, false);
    let segmented = legacy_log_source(true, true);
    let stopped = legacy_log_source(false, false);
    assert((needed <==> live && !captured) && uncaptured && !segmented && !stopped); // checks legacy_log_source_rule with legacy_log_budget_client::check_legacy_log_source in inactivity_log_budget::only_live_uncaptured_agent_heads_are_read
}

pub fn check_record_legacy_head() {
    let capped = record_legacy_head(256, 256, 0, 1);
    let filled = record_legacy_head(255, 256, 255, 1);
    let saturated = record_legacy_head(1, 256, u64::MAX, 1);
    assert(capped is None && filled == Some(256) && saturated == Some(u64::MAX)); // checks record_legacy_head_rule with legacy_log_budget_client::check_record_legacy_head in inactivity_log_budget::legacy_head_cap_precedes_the_saturated_sum
}

pub fn check_legacy_log_probe(ids: &[i32]) {
    let probe = legacy_log_probe(ids, 256);
    let large = legacy_log_probe(ids, 257);
    let literal = [7, 4];
    let selected = legacy_log_probe(&literal, 256);
    let ghost exact = (probe is Empty <==> ids@.len() == 0) && large is ExpectedRows
        && (selected matches Probe::Read { ids: chosen, limit, hint }
            && chosen@ =~= seq![7i32, 4i32] && limit == 257 && hint@ == "agent_log_sequence"@);
    assert(exact); // checks legacy_log_probe_rule with legacy_log_budget_client::check_legacy_log_probe in inactivity_log_budget::legacy_probe_keeps_the_requested_ids_and_one_extra_row
}

pub fn check_legacy_log_totals(rows: Option<i64>, bytes: Option<i64>) {
    let both_high = legacy_log_totals(Some(257), Some(4194305));
    let bytes_high = legacy_log_totals(Some(256), Some(4194305));
    let missing = legacy_log_totals(Some(257), None);
    let fits = legacy_log_totals(Some(256), Some(4194304));
    let actual = legacy_log_totals(rows, bytes);
    let ghost exact = both_high is Rows && bytes_high is Bytes && missing is Invalid && fits is Fits
        && (rows is None || bytes is None ==> actual is Invalid);
    assert(exact); // checks legacy_log_totals_rule with legacy_log_budget_client::check_legacy_log_totals in inactivity_log_budget::legacy_totals_require_positive_values_before_either_cap_wins
}

}
