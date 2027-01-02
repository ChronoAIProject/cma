use cma_usage::report_trace_rules::{arithmetic::*, stages::{initial_progress, observed_stage_label, Outcome, Stage}};
use vstd::prelude::*;

verus! {

fn preserves_stage_labels(stage: Stage) {
    let actual = stage.label();
    assert((stage is Allocation) <==> actual@ == "allocation"@); // checks stage_label as report_trace_stage_label with report_trace_client::preserves_stage_labels in report_trace_boundary::trace_keeps_opaque_report_digest_and_exact_stage_labels
    let authority = Stage::Authority.label();
    assert(authority@ == "authority"@);
}

fn preserves_stage_slots(stage: Stage) {
    let actual = stage.slot();
    assert((stage is Allocation) <==> actual == 1); // checks stage_slot as report_trace_stage_slot with report_trace_client::preserves_stage_slots in report_trace_boundary::trace_keeps_opaque_report_digest_and_exact_stage_labels
    let authority = Stage::Authority.slot();
    assert(authority == 5);
}

fn preserves_outcome_labels(value: Outcome) {
    let actual = value.label();
    assert((value is Failed) <==> actual@ == "failed"@); // checks outcome_label as report_trace_outcome_label with report_trace_client::preserves_outcome_labels in report_trace_boundary::trace_keeps_opaque_report_digest_and_exact_stage_labels
    let cancelled = Outcome::Cancelled.label();
    assert(cancelled@ == "cancelled"@);
}

fn initializes_detached_trace() {
    let actual = initial_progress();
    assert(actual.failed_stage is None);
    assert(actual.outcome is Cancelled); // checks report_trace_new_rule as report_trace_new with report_trace_client::initializes_detached_trace in report_trace_boundary::trace_records_failure_until_completion_and_preserves_the_failed_stage
}

fn observes_stage_result_and_preserves_previous_failure() {
    let mut actual = initial_progress();
    actual.observe(Stage::Inventory, false);
    assert(actual.failed_stage == Some(Stage::Inventory)); // checks report_trace_observe_rule as report_trace_observe with report_trace_client::observes_stage_result_and_preserves_previous_failure in report_trace_boundary::trace_records_failure_until_completion_and_preserves_the_failed_stage
    assert(actual.outcome is Failed);
    actual.observe(Stage::Authority, true);
    assert(actual.failed_stage == Some(Stage::Inventory));
    assert(actual.outcome is Failed);
}

fn records_finish_without_changing_failed_stage() {
    let mut actual = initial_progress();
    actual.observe(Stage::Allocation, false);
    actual.finish(true);
    assert(actual.outcome is Complete); // checks report_trace_finish_rule as report_trace_finish with report_trace_client::records_finish_without_changing_failed_stage in report_trace_boundary::trace_records_failure_until_completion_and_preserves_the_failed_stage
    assert(actual.failed_stage == Some(Stage::Allocation));
    actual.finish(false);
    assert(actual.outcome is Failed);
    assert(actual.failed_stage == Some(Stage::Allocation));
}

fn absent_and_failed_stages_keep_distinct_labels() {
    let missing = observed_stage_label(None);
    let allocation = observed_stage_label(Some(Stage::Allocation));
    assert(missing@ == "none"@ && allocation@ == "allocation"@); // checks observed_stage_label_rule as report_trace_observed_stage_label with report_trace_client::absent_and_failed_stages_keep_distinct_labels in report_trace_boundary::trace_keeps_opaque_report_digest_and_exact_stage_labels
}

fn elapsed_microseconds_keep_only_the_lowest_sixty_four_bits() {
    let ordinary = recorded_micros(17);
    let wrapped = recorded_micros(18_446_744_073_709_551_620u128);
    assert(ordinary == 17 && wrapped == 4); // checks recorded_micros_rule as report_trace_recorded_micros with report_trace_client::elapsed_microseconds_keep_only_the_lowest_sixty_four_bits in report_trace_boundary::trace_preserves_millisecond_floor_and_never_underflows_other_time
}

fn sample_increment_preserves_counts_and_distinguishes_overflow() {
    let regular = sample_total(17, 5);
    let largest = sample_total(u64::MAX - 1, 1);
    let overflow = sample_total(u64::MAX, 1);
    assert(regular == Some(22) && largest == Some(u64::MAX) && overflow.is_none()); // checks checked_sample_rule as report_trace_sample_total with report_trace_client::sample_increment_preserves_counts_and_distinguishes_overflow in report_trace_boundary::trace_preserves_millisecond_floor_and_never_underflows_other_time
}

fn trace_clips_only_the_unattributed_microseconds() {
    let exact = elapsed_fields_for_log(2_500, 1_800);
    let over = elapsed_fields_for_log(499, 500);
    assert(exact == (2, 700) && over == (0, 0)); // checks elapsed_fields_rule as report_trace_elapsed_fields with report_trace_client::trace_clips_only_the_unattributed_microseconds in report_trace_boundary::trace_preserves_millisecond_floor_and_never_underflows_other_time
}
}
