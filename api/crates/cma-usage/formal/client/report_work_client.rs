use cma_usage::report_work_rules::*;
use vstd::prelude::*;

verus! {

pub fn raw_chunk_size_uses_signed_checked_accumulation() {
    let total = report_chunk_add(90, 30);
    let too_large = report_chunk_add(i64::MAX, 1);
    let too_small = report_chunk_add(i64::MIN, -1);
    assert(total == Some(120) && too_large.is_none() && too_small.is_none()); // checks report_chunk_add_rule as report_chunk_add with report_work_client::raw_chunk_size_uses_signed_checked_accumulation in report_work_boundary::report_chunk_keeps_original_signed_limit_and_nonempty_inserts
}

pub fn exact_limit_is_admitted_but_the_next_byte_is_refused() {
    let equal = report_chunk_admitted(1000, 1000);
    let over = report_chunk_admitted(1001, 1000);
    assert(equal && !over); // checks report_chunk_admitted_rule as report_chunk_admitted with report_work_client::exact_limit_is_admitted_but_the_next_byte_is_refused in report_work_boundary::report_chunk_keeps_original_signed_limit_and_nonempty_inserts
}

pub fn claim_cleans_rows_then_charts_then_only_a_present_projection() {
    let ordinary = report_claim_cleanup(false);
    let projected = report_claim_cleanup(true);
    assert((ordinary@[0] matches Some(ReportCleanupFamily::Rows)) // checks report_claim_cleanup_rule as report_claim_cleanup with report_work_client::claim_cleans_rows_then_charts_then_only_a_present_projection in report_work_boundary::report_claim_cleanup_only_removes_the_present_projection_after_children
        && (ordinary@[1] matches Some(ReportCleanupFamily::Charts)) && ordinary@[2].is_none()
        && (projected@[2] matches Some(ReportCleanupFamily::Projection)));
}

pub fn report_fence_retains_ordinary_and_view_custody_and_both_time_fields() {
    let legacy = report_claim_fence("report", 8, "worker", false);
    let retained = report_claim_fence("retained", 9, "holder", true);
    assert(legacy.report_id@ == "report"@ && legacy.generation == 8 && legacy.holder@ == "worker"@ // checks report_claim_fence_rule as report_claim_fence with report_work_client::report_fence_retains_ordinary_and_view_custody_and_both_time_fields in report_work_boundary::report_lease_fence_preserves_worker_and_both_strict_server_deadlines
        && legacy.state@ == "running"@ && retained.report_id@ == "retained"@ && retained.generation == 9
        && retained.holder@ == "holder"@ && retained.state@ == "view_running"@
        && retained.lease_time_field@ == "$lease_until"@ && retained.report_time_field@ == "$logical_expires_at"@
        && legacy.later_than@ == "$gt"@ && retained.later_than@ == "$gt"@);
}

pub fn only_the_first_worker_generation_can_defer_for_pressure() {
    let current = report_pressure_deferral(1);
    let successor = report_pressure_deferral(2);
    assert((current matches Some(plan) && plan.recent_seconds == 30 && plan.continuation_seconds == 70 // checks report_pressure_deferral_rule as report_pressure_deferral with report_work_client::only_the_first_worker_generation_can_defer_for_pressure in report_work_boundary::report_pressure_and_terminal_plans_preserve_the_existing_paths
        && plan.retry_seconds == 5) && successor.is_none());
}

pub fn report_completion_preserves_retained_expiry_and_exact_status() {
    let retained = report_finish_plan(false, Some(86_400));
    let ordinary = report_finish_plan(true, None);
    assert(!retained.complete && retained.report_status is Failed && retained.ordinary_state@ == "failed"@ // checks report_finish_plan_rule as report_finish_plan with report_work_client::report_completion_preserves_retained_expiry_and_exact_status in report_work_boundary::report_pressure_and_terminal_plans_preserve_the_existing_paths
        && retained.retained_expiry == Some(86_400) && ordinary.complete && ordinary.report_status is Ready
        && ordinary.ordinary_state@ == "ready"@ && ordinary.retained_expiry.is_none());
}

pub fn claim_reads_only_live_jobs_in_the_original_eligibility_order() {
    let plan = report_claim_plan(83);
    assert(plan.expires_after == 83 && plan.expiry_operator@ == "$gt"@ && plan.lease_operator@ == "$lte"@ // checks report_claim_plan_rule as report_claim_plan with report_work_client::claim_reads_only_live_jobs_in_the_original_eligibility_order in report_work_boundary::report_claim_filter_honors_distinct_states_and_clock_edges
        && plan.slot_seconds == 70 && plan.generation_step == 1
        && plan.candidates@[0].state@ == "pending"@ && !plan.candidates@[0].retained && !plan.candidates@[0].expired_lease
        && plan.candidates@[1].state@ == "running"@ && !plan.candidates@[1].retained && plan.candidates@[1].expired_lease
        && plan.candidates@[2].state@ == "view_pending"@ && plan.candidates@[2].retained && !plan.candidates@[2].expired_lease
        && plan.candidates@[3].state@ == "view_running"@ && plan.candidates@[3].retained && plan.candidates@[3].expired_lease);
}

pub fn persistent_rows_keep_identity_and_drop_transient_lifecycle() {
    let source = report_row_storage("report", "sandbox", "owner", true);
    let already_clean = report_row_storage("report", "sandbox", "owner", false);
    assert(source.report_id@ == "report"@ && source.sandbox_id@ == "sandbox"@ && source.owner@ == "owner"@ // checks report_row_storage_rule as report_row_storage with report_work_client::persistent_rows_keep_identity_and_drop_transient_lifecycle in report_work_boundary::report_retained_bson_drops_lifecycle_and_keeps_original_sort_values
        && source.strip_lifecycle && !already_clean.strip_lifecycle && source.schema == 1 && source.cleanup_grace == 60);
}

pub fn chunk_update_preserves_room_and_both_insert_counts() {
    let rows = report_chunk_writes(15, 20, 3, 0);
    let charts = report_chunk_writes(20, 20, 0, 9);
    assert(rows.room == 5 && rows.rows == 3 && rows.charts == 0 && rows.insert_rows && !rows.insert_charts // checks report_chunk_writes_rule as report_chunk_writes with report_work_client::chunk_update_preserves_room_and_both_insert_counts in report_work_boundary::report_chunk_keeps_original_signed_limit_and_nonempty_inserts
        && charts.room == 0 && charts.rows == 0 && charts.charts == 9 && !charts.insert_rows && charts.insert_charts);
}

pub fn allocated_sort_keeps_signed_zero_and_holds_infinity_and_nan() {
    assert(0x8000_0000_0000_0000u64 & 0x7ff0_0000_0000_0000u64 == 0u64) by(bit_vector);
    assert(0x7ff0_0000_0000_0000u64 & 0x7ff0_0000_0000_0000u64 == 0x7ff0_0000_0000_0000u64) by(bit_vector);
    assert(0xfff8_0000_0000_0001u64 & 0x7ff0_0000_0000_0000u64 == 0x7ff0_0000_0000_0000u64) by(bit_vector);
    let signed_zero = report_sort_allocated(0x8000_0000_0000_0000);
    let infinity = report_sort_allocated(0x7ff0_0000_0000_0000);
    let nan = report_sort_allocated(0xfff8_0000_0000_0001);
    assert(signed_zero == ReportSortValue::Number(0x8000_0000_0000_0000) && infinity is Missing && nan is Missing); // checks report_sort_allocated_rule as report_sort_allocated with report_work_client::allocated_sort_keeps_signed_zero_and_holds_infinity_and_nan in report_work_boundary::report_retained_bson_drops_lifecycle_and_keeps_original_sort_values
}

pub fn report_sort_preserves_each_source_and_explicit_status() {
    assert(4u64 & 0x7ff0_0000_0000_0000u64 == 0u64) by(bit_vector);
    assert(0x7ff8_0000_0000_0000u64 & 0x7ff0_0000_0000_0000u64 == 0x7ff0_0000_0000_0000u64) by(bit_vector);
    assert(6u64 & 0x7ff0_0000_0000_0000u64 == 0u64) by(bit_vector);
    let plan = report_row_sort_plan(ReportSortFields {
        name: "ABC", owner: "owner", status_override: Some("requested"), status_fallback: "stored",
        last_activity: Some(31), cpu_mean: Some(12), memory_mean: None, disk_latest: Some(30),
        allocated_cpu: 4, allocated_memory: 0x7ff8_0000_0000_0000, allocated_disk: 6,
    });
    assert((plan@[0].1 matches ReportSortValue::Lowercase(name) && name@ == "ABC"@) // checks report_row_sort_plan_rule as report_row_sort_plan with report_work_client::report_sort_preserves_each_source_and_explicit_status in report_work_boundary::report_retained_bson_drops_lifecycle_and_keeps_original_sort_values
        && (plan@[1].1 matches ReportSortValue::Text(owner) && owner@ == "owner"@)
        && (plan@[2].1 matches ReportSortValue::Text(status) && status@ == "requested"@)
        && plan@[3].1 == ReportSortValue::Signed(31) && plan@[4].1 == ReportSortValue::Number(12)
        && plan@[5].1 is Missing && plan@[6].1 == ReportSortValue::Number(30)
        && plan@[7].1 == ReportSortValue::Number(4) && plan@[8].1 is Missing && plan@[9].1 == ReportSortValue::Number(6));
}

}
