use cma_usage::{report_admission_rules::*, sandbox_metrics::MetricsError};
use vstd::prelude::*;

verus! {

fn check_admission_minute(at: u64) {
    let minute = admission_minute(at);
    assert(minute as int * 60 <= at as int && (at as int) < (minute as int + 1) * 60); // checks admission_minute_rule as export_admission_minute with check_admission_minute in report_admission::pins_minute_and_reuse_order
    let before = admission_minute(59);
    assert(before == 0);
    let boundary = admission_minute(60);
    assert(boundary == 1);
}

fn check_admission_reuse() {
    let failed = reuse_admission(true, Some("retired"), 100, 100);
    assert(failed matches Err(error) && error is Unavailable); // checks reuse_admission_rule as export_reuse_admission with check_admission_reuse in report_admission::pins_minute_and_reuse_order
    let expired = reuse_admission(false, None, 100, 100);
    assert(expired matches Err(error) && error is Expired);
    let retired = reuse_admission(false, Some("view_retired"), 101, 100);
    assert(retired matches Err(error) && error is Expired);
    let reusable = reuse_admission(false, None, 101, 100);
    assert(reusable is Ok);
}

fn check_admission_reservation() {
    let last = admission_reservation(90, 100, 10);
    assert(last == (true, false)); // checks admission_reservation_rule as export_admission_reservation with check_admission_reservation in report_admission::pins_budget_precedence_and_exact_limits
    let refused = admission_reservation(91, 100, 10);
    assert(refused == (false, false));
    let wraps = admission_reservation(0, i64::MIN, 1);
    assert(wraps == (true, true));
}

fn check_admission_capacity() {
    let (allowed, overflow) = admission_capacity(90, 40, 100, 50, 10, 7, 8);
    assert(allowed is Ok && !overflow);
    let (full, overflow) = admission_capacity(90, 40, 100, 50, 10, 8, 8);
    assert((full matches Err(error) && error is Busy) && !overflow); // checks admission_capacity_rule as export_admission_capacity with check_admission_capacity in report_admission::pins_budget_precedence_and_exact_limits
    let (global_refusal, skipped_overflow) = admission_capacity(91, 0, 100, i64::MIN, 10, 0, 8);
    assert(global_refusal is Err && !skipped_overflow);
    let (tenant_refusal, overflow) = admission_capacity(90, 41, 100, 50, 10, 0, 8);
    assert(tenant_refusal is Err && !overflow);
}

fn check_report_replacement() {
    let replacement = report_replacement("old-id", "prior-query", 4, "ready", 1500);
    assert(replacement.id@ == "old-id"@ && replacement.hash@ == "prior-query"@); // checks report_replacement_rule as export_report_replacement with check_report_replacement in report_admission::pins_replacement_and_pending_record
    assert(replacement.generation == 4 && replacement.state@ == "ready"@ && replacement.expires == 1500);
}

fn check_pending_report() {
    let pending = pending_report("query", "owner", true, 1000, 300);
    assert(pending.hash@ == "query"@ && pending.principal@ == "owner"@ && pending.admin);
    assert(pending.prefix@ == "/api/v1/admin/usage/metrics"@ && pending.cutoff == 880);
    assert(pending.expires == 1600 && pending.reserved_bytes == 300); // checks pending_report_rule as export_pending_report with check_pending_report in report_admission::pins_replacement_and_pending_record
    assert(!pending.expiry_overflow && pending.created_storage == 1000 && pending.expires_storage == 1600);
    let rollover = pending_report("query", "owner", false, u64::MAX, 1);
    assert(rollover.prefix@ == "/api/v1/usage/metrics"@ && rollover.expiry_overflow);
    assert(rollover.expires == 599 && rollover.created_storage == -1 && rollover.expires_storage == 599);
}

fn check_admission_notice() {
    let notice = admission_notice(7, 100, 30);
    assert(notice.0 == 8 && notice.1 == 130 && !notice.2); // checks admission_notice_rule as export_admission_notice with check_admission_notice in report_admission::pins_replacement_and_pending_record
    let overflow = admission_notice(u64::MAX, i64::MAX, 1);
    assert(overflow.0 == 0 && overflow.1 == i64::MIN && overflow.2);
}
}
