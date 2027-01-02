use cma_sandbox_domain::lease::MajorOpKind;
use cma_usage::report_lifecycle_rules::*;
use vstd::prelude::*;

verus! {

pub fn inventory_requires_the_original_owner_and_respects_quarantine() {
    let active = LiveStatus { owner: "same", status: "active", parked: true };
    let parked = inventory_status("same", "active", false, Some(active));
    let held = inventory_status("same", "retired", true, Some(active));
    let foreign = inventory_status("other", "active", false, Some(active));
    let old = inventory_status("other", "retired", false, Some(active));
    assert((parked matches ReportStatusClass::Known(status) && status@ == "failed"@) // checks inventory_status_rule as inventory_status with report_lifecycle_client::inventory_requires_the_original_owner_and_respects_quarantine in report_lifecycle_boundary::report_inventory_checks_owner_before_live_status_and_keeps_retired_fallback
        && held is Unavailable && foreign is Unavailable
        && (old matches ReportStatusClass::Known(status) && status@ == "retired"@));
}

pub fn unavailable_status_never_matches_a_live_status_filter() {
    let found = ReportStatusClass::Known("active").matches_filter("active");
    let foreign = ReportStatusClass::Known("paused").matches_filter("active");
    let held = ReportStatusClass::Unavailable.matches_filter("unavailable");
    assert(found && !foreign && !held); // checks status_filter_rule as status_filter with report_lifecycle_client::unavailable_status_never_matches_a_live_status_filter in report_lifecycle_boundary::report_inventory_checks_owner_before_live_status_and_keeps_retired_fallback
}

pub fn exact_status_sort_keys_keep_the_unavailable_bucket() {
    let live = ReportStatusClass::Known("paused").sort_key();
    let held = ReportStatusClass::Unavailable.sort_key();
    assert(live@ == "paused"@ && held@ == "unavailable"@); // checks status_sort_key_rule as status_sort_key with report_lifecycle_client::exact_status_sort_keys_keep_the_unavailable_bucket in report_lifecycle_boundary::report_inventory_checks_owner_before_live_status_and_keeps_retired_fallback
}

pub fn retained_sort_only_reads_authoritative_nonparked_status() {
    let held = retained_status_sort("old", Some(RetainedLifecycle { authoritative: false, status: Some("active"), parked: Some(true) }));
    let parked = retained_status_sort("old", Some(RetainedLifecycle { authoritative: true, status: Some("active"), parked: Some(true) }));
    let present = retained_status_sort("old", Some(RetainedLifecycle { authoritative: true, status: Some("active"), parked: Some(false) }));
    let missing = retained_status_sort("old", Some(RetainedLifecycle { authoritative: true, status: None, parked: None }));
    assert(held@ == "unavailable"@ && parked@ == "failed"@ && present@ == "active"@ && missing@ == "old"@); // checks retained_status_sort_rule as retained_status_sort with report_lifecycle_client::retained_sort_only_reads_authoritative_nonparked_status in report_lifecycle_boundary::report_sort_fallback_respects_unavailable_and_parked_lifecycle_first
}

pub fn a_present_unreadable_or_foreign_row_cannot_supply_retired_authority() {
    let observed = LiveStatus { owner: "owner", status: "paused", parked: true };
    let current = row_lifecycle("owner", "active", LiveObservation::Read(observed, Some(MajorOpKind::PauseSandbox)));
    let foreign = row_lifecycle("other", "retired", LiveObservation::Read(observed, None));
    let corrupt = row_lifecycle("owner", "retired", LiveObservation::Unavailable);
    let retired = row_lifecycle("owner", "retired", LiveObservation::Absent);
    let current_missing = row_lifecycle("owner", "active", LiveObservation::Absent);
    assert((current matches RowLifecycle::Current { status, parked, purpose } && status@ == "paused"@ && parked // checks row_lifecycle_rule as row_lifecycle with report_lifecycle_client::a_present_unreadable_or_foreign_row_cannot_supply_retired_authority in report_lifecycle_boundary::report_hydration_displays_current_operation_only_for_the_actual_owner
        && (purpose matches Some(label) && label@ == "pause"@))
        && foreign is Unavailable && corrupt is Unavailable && retired is Retired && current_missing is Unavailable);
}

pub fn hydration_batch_preserves_the_driver_limit_and_fallback(input: usize) {
    let empty = lifecycle_batch_size(0);
    let small = lifecycle_batch_size(14);
    let limit = lifecycle_batch_size(4_294_967_295);
    let batch = lifecycle_batch_size(input);
    assert(empty == 0 && small == 14 && limit == 4_294_967_295 // checks lifecycle_batch_size_rule as lifecycle_batch_size with report_lifecycle_client::hydration_batch_preserves_the_driver_limit_and_fallback in report_lifecycle_boundary::report_hydration_separates_held_ids_read_failures_and_driver_count
        && (input > 4_294_967_295 ==> batch == 200));
}

pub fn report_lifecycle_only_displays_pause_revive_and_image_rotation() {
    use MajorOpKind::*;
    let pause = report_operation_purpose(Some(PauseSandbox));
    let revive = report_operation_purpose(Some(ReviveSandbox));
    let rotation = report_operation_purpose(Some(UpdateSandboxImage));
    let turn = report_operation_purpose(Some(Turn));
    let none = report_operation_purpose(None);
    assert((pause matches Some(label) && label@ == "pause"@) // checks report_operation_purpose_rule as report_operation_purpose with report_lifecycle_client::report_lifecycle_only_displays_pause_revive_and_image_rotation in report_lifecycle_boundary::report_hydration_displays_current_operation_only_for_the_actual_owner
        && (revive matches Some(label) && label@ == "revive"@)
        && (rotation matches Some(label) && label@ == "image_rotation"@)
        && turn.is_none() && none.is_none());
}

pub fn one_report_row_requires_a_live_read_and_zero_rows_do_not() {
    let empty = hydration_has_rows(0);
    let one = hydration_has_rows(1);
    assert(!empty && one); // checks hydration_has_rows_rule as hydration_has_rows with report_lifecycle_client::one_report_row_requires_a_live_read_and_zero_rows_do_not in report_lifecycle_boundary::report_hydration_separates_held_ids_read_failures_and_driver_count
}

pub fn timeout_and_driver_failure_both_withhold_the_live_read() {
    let good = hydration_reply::<u8, u8, u8>(Ok(Ok(12)));
    let rejected = hydration_reply::<u8, u8, u8>(Ok(Err(9)));
    let timed_out = hydration_reply::<u8, u8, u8>(Err(8));
    assert(good == Some(12) && rejected.is_none() && timed_out.is_none()); // checks hydration_reply_rule as hydration_reply with report_lifecycle_client::timeout_and_driver_failure_both_withhold_the_live_read in report_lifecycle_boundary::report_hydration_separates_held_ids_read_failures_and_driver_count
}

pub fn corrupt_identity_is_skipped_and_quarantine_prevents_decoding() {
    let absent = hydration_source(None, true);
    let held = hydration_source(Some("held"), true);
    let read = hydration_source(Some("read"), false);
    assert(absent.is_none() && (held matches Some(HydrationSource::Hold(id)) && id@ == "held"@) // checks hydration_source_rule as hydration_source with report_lifecycle_client::corrupt_identity_is_skipped_and_quarantine_prevents_decoding in report_lifecycle_boundary::report_hydration_separates_held_ids_read_failures_and_driver_count
        && (read matches Some(HydrationSource::Decode(id)) && id@ == "read"@));
}

}
