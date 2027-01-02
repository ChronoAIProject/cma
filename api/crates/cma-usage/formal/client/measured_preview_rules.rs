use cma_usage::measured_index_reader_rules::measured_index_single_answer;
use cma_usage::measured_preview_rules::*;
use cma_usage::sandbox_metrics::measured_evidence::{
    interval::{CpuSeconds, Quantity, Unresolved},
    EvidenceError,
};
use vstd::prelude::*;

verus! {
pub fn check_preview_window() {
    let window = measured_preview_window(17, 24);
    let overflow_to = measured_preview_window(17, u64::MAX);
    let overflow_from = measured_preview_window(u64::MAX, 24);
    assert(window == Some((17_000u64, 24_000u64)) && overflow_to.is_none() && overflow_from.is_none()); // checks measured_preview_window_rule as measured_preview_window with measured_preview_rules::check_preview_window in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
}

pub fn check_preview_fetch() {
    let normal = measured_preview_fetch(16_384);
    let empty = measured_preview_fetch(0);
    assert(normal == 16_385 && empty == 1); // checks measured_preview_fetch_rule as measured_preview_fetch with measured_preview_rules::check_preview_fetch in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
}

pub fn check_preview_scan() {
    let exact = measured_preview_scan(5, 7, 5, 7);
    let extra_row = measured_preview_scan(6, 7, 5, 7);
    let extra_byte = measured_preview_scan(5, 8, 5, 7);
    assert(exact && !extra_row && !extra_byte); // checks measured_preview_scan_rule as measured_preview_scan with measured_preview_rules::check_preview_scan in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
}

pub fn check_preview_retain() {
    let conflict = measured_preview_retain(true, Some(&1u8));
    let primary = measured_preview_retain::<u8>(false, None);
    let duplicate = measured_preview_retain(false, Some(&1u8));
    assert(conflict is AddConflict && primary is SetSample && duplicate is ReplaceAndRefuse); // checks measured_preview_retain_rule as measured_preview_retain with measured_preview_rules::check_preview_retain in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
}

pub fn check_preview_conflict() {
    let match_evidence = measured_preview_conflict(Err(EvidenceError::ConflictingObservation));
    let wrong_attribution = measured_preview_conflict(Err(EvidenceError::Attribution));
    let repeated = measured_preview_conflict(Ok(()));
    assert(match_evidence && !wrong_attribution && !repeated); // checks measured_preview_conflict_rule as measured_preview_conflict with measured_preview_rules::check_preview_conflict in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
}

pub fn check_preview_in_window() {
    let start = measured_preview_in_window(4, 7, 4);
    let end = measured_preview_in_window(4, 7, 7);
    let before = measured_preview_in_window(4, 7, 3);
    assert(start && !end && !before); // checks measured_preview_in_window_rule as measured_preview_in_window with measured_preview_rules::check_preview_in_window in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
}

pub fn check_preview_select_series() {
    let before = measured_preview_select_series(4, 7, 3, || -> (result: Result<bool, u8>)
        requires false
        ensures result == Err(9)
        { Err(9) });
    let start_answer = || -> (result: Result<bool, u8>)
        ensures result == Ok(true)
        { Ok(true) };
    assert(measured_index_single_answer(start_answer, Ok(true)));
    let start = measured_preview_select_series(4, 7, 4, start_answer);
    let foreign_answer = || -> (result: Result<bool, u8>)
        ensures result == Ok(false)
        { Ok(false) };
    assert(measured_index_single_answer(foreign_answer, Ok(false)));
    let foreign = measured_preview_select_series(4, 7, 5, foreign_answer);
    let failed_answer = || -> (result: Result<bool, u8>)
        ensures result == Err(3)
        { Err(3) };
    assert(measured_index_single_answer(failed_answer, Err(3)));
    let failed = measured_preview_select_series(4, 7, 5, failed_answer);
    let end = measured_preview_select_series(4, 7, 7, || -> (result: Result<bool, u8>)
        requires false
        ensures result == Err(9)
        { Err(9) });
    assert(before == Ok(false) && start == Ok(true) && foreign == Ok(false) // checks measured_preview_select_series_rule as measured_preview_select_series with measured_preview_rules::check_preview_select_series in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
        && failed == Err(3) && end == Ok(false));
}

pub fn check_preview_disputed() {
    let empty = measured_preview_disputed::<u8>(&[]);
    let disputed = measured_preview_disputed(&[7u8]);
    assert(!empty && disputed); // checks measured_preview_disputed_rule as measured_preview_disputed with measured_preview_rules::check_preview_disputed in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
}

pub fn check_preview_status() {
    let empty = measured_preview_status(0);
    let covered = measured_preview_status(1);
    proof {
        reveal_strlit("no_interval_coverage");
        reveal_strlit("preview");
    }
    assert(empty@ == "no_interval_coverage"@ && covered@ == "preview"@); // checks measured_preview_status_rule as measured_preview_status with measured_preview_rules::check_preview_status in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
}

pub fn check_preview_interval() {
    let cpu = measured_preview_interval(Ok(Quantity::Cpu(CpuSeconds {
        significand: u64::MAX as u128 + 1, exponent: -3,
    })));
    let bytes = measured_preview_interval(Ok(Quantity::ByteMilliseconds(900_001)));
    let reset = measured_preview_interval(Err(Unresolved::CounterReset));
    proof {
        reveal_strlit("counter_reset");
    }
    assert((cpu matches PreviewInterval::Cpu { significand, exponent } // checks measured_preview_interval_rule as measured_preview_interval with measured_preview_rules::check_preview_interval in measured_index_boundary::preview_boundaries_keep_cutoff_dispute_and_exact_quantity
        && significand == u64::MAX as u128 + 1 && exponent == -3)
        && (bytes matches PreviewInterval::Bytes(actual) && actual == 900_001u128)
        && (reset matches PreviewInterval::Unresolved(reason) && reason@ == "counter_reset"@));
}
}
