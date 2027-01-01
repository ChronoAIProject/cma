use cma_usage::{report_read_rules::*, sandbox_metrics::{MetricsError, ReportStatus}};
use vstd::prelude::*;

verus! {

pub fn disabled_and_unlisted_views_do_not_read_retained_pointers() {
    let disabled = report_retained_route(false, true);
    let unlisted = report_retained_route(true, false);
    let retained = report_retained_route(true, true);
    assert(disabled is Disabled && unlisted is OnDemand && retained is Retained); // checks report_retained_route_rule as report_retained_route with retained_report_view_client::disabled_and_unlisted_views_do_not_read_retained_pointers in retained_report_view_boundary::retained_route_and_pointer_use_the_original_policy_and_tags
}

pub fn latest_requires_ready_and_active_requires_pending_before_selection() {
    let latest = report_retained_candidate(false, &ReportStatus::Ready);
    let unfinished = report_retained_candidate(false, &ReportStatus::Pending);
    let active = report_retained_candidate(true, &ReportStatus::Pending);
    let raced = report_retained_candidate(true, &ReportStatus::Ready);
    assert(latest is CheckSelection && unfinished is Refuse && active is CheckSelection // checks report_retained_candidate_rule as report_retained_candidate with retained_report_view_client::latest_requires_ready_and_active_requires_pending_before_selection in retained_report_view_boundary::retained_route_and_pointer_use_the_original_policy_and_tags
        && (raced matches RetainedCandidate::Retry(seconds) && seconds == 2));
}

pub fn rejected_selection_refuses_and_selection_errors_survive() {
    let matching = report_view_selection_result(Ok(true));
    let foreign = report_view_selection_result(Ok(false));
    let expired = report_view_selection_result(Err(MetricsError::Expired));
    assert(matching == Ok(()) && foreign == Err(MetricsError::Unavailable) // checks report_view_selection_result_rule as report_view_selection_result with retained_report_view_client::rejected_selection_refuses_and_selection_errors_survive in retained_report_view_boundary::retained_route_and_pointer_use_the_original_policy_and_tags
        && expired == Err(MetricsError::Expired));
}

pub fn completed_job_reports_the_actual_nonnegative_generated_time() {
    let first = report_view_completion_time(Some(0));
    let generated = report_view_completion_time(Some(7));
    let missing = report_view_completion_time(None);
    let negative = report_view_completion_time(Some(-1));
    assert(first == Ok(0) && generated == Ok(7) && missing == Err(MetricsError::Unavailable) // checks report_view_completion_time_rule as report_view_completion_time with retained_report_view_client::completed_job_reports_the_actual_nonnegative_generated_time in retained_report_view_boundary::retained_namespace_requires_the_exact_generation_and_time
        && negative == Err(MetricsError::Unavailable));
}

pub fn refresh_pressure_defers_only_with_a_ready_report_and_preserves_other_errors() {
    let kept = report_enqueue_refresh(true, Err(MetricsError::Busy));
    let absent = report_enqueue_refresh(false, Err(MetricsError::Unavailable));
    let denied = report_enqueue_refresh(true, Err(MetricsError::Forbidden));
    let pending = report_enqueue_refresh(false, Ok("report_queued".to_owned()));
    assert(kept matches Ok(RetainedEnqueueAction::Defer(seconds)) && seconds == 30); // checks report_enqueue_refresh_rule as report_enqueue_refresh with retained_report_view_client::refresh_pressure_defers_only_with_a_ready_report_and_preserves_other_errors in retained_report_view_boundary::retained_refresh_respects_ready_evidence_and_active_races
    assert(absent == Err(MetricsError::Unavailable) && denied == Err(MetricsError::Forbidden)
        && (pending matches Ok(RetainedEnqueueAction::Pending(id)) && id@ == "report_queued"@));
}

pub fn active_refresh_defers_expiry_and_unavailability_but_returns_other_errors() {
    let expired = report_active_refresh_error(MetricsError::Expired);
    let unavailable = report_active_refresh_error(MetricsError::Unavailable);
    let busy = report_active_refresh_error(MetricsError::Busy);
    let forbidden = report_active_refresh_error(MetricsError::Forbidden);
    assert(expired == Ok(2) && unavailable == Ok(2) // checks report_active_refresh_error_rule as report_active_refresh_error with retained_report_view_client::active_refresh_defers_expiry_and_unavailability_but_returns_other_errors in retained_report_view_boundary::retained_refresh_respects_ready_evidence_and_active_races
        && busy == Err(MetricsError::Busy) && forbidden == Err(MetricsError::Forbidden));
}

pub fn retained_pointer_refuses_bad_tags_and_expires_at_the_exact_cutoff() {
    let malformed = report_latest_pointer(Some(Some("report")), Some(None), Some(11), 10);
    let missing = report_latest_pointer(None, Some(Some("active")), None, 10);
    let absent_retention = report_latest_pointer(Some(Some("report")), None, None, 10);
    let equal = report_latest_pointer(Some(Some("report")), None, Some(10), 10);
    let open = report_latest_pointer(Some(Some("report")), None, Some(11), 10);
    assert(malformed is InvalidId && missing is Empty && absent_retention is InvalidRetention && equal is Expired // checks report_latest_pointer_rule as report_latest_pointer with retained_report_view_client::retained_pointer_refuses_bad_tags_and_expires_at_the_exact_cutoff in retained_report_view_boundary::retained_route_and_pointer_use_the_original_policy_and_tags
        && (open matches RetainedViewPointer::Latest(id) && id@ == "report"@));
}

pub fn namespace_completion_binds_both_generation_and_nonnegative_time() {
    let same = report_namespace_time(5, Some(5), Some(7), Some(7));
    let wrong_gen = report_namespace_time(5, Some(6), Some(7), Some(7));
    let wrong_time = report_namespace_time(5, Some(5), Some(7), Some(8));
    let negative = report_namespace_time(5, Some(5), Some(-1), Some(-1));
    assert((same matches RetainedNamespaceTime::Generated(seconds) && seconds == 7) // checks report_namespace_time_rule as report_namespace_time with retained_report_view_client::namespace_completion_binds_both_generation_and_nonnegative_time in retained_report_view_boundary::retained_namespace_requires_the_exact_generation_and_time
        && wrong_gen is GenerationMismatch && wrong_time is TimeMismatch && negative is InvalidPointerTime);
}

pub fn latest_refresh_uses_inclusive_age_and_prefers_an_explicit_request() {
    let fresh = report_view_refresh_plan(Some(20), 29, 10, false, Some("active"));
    let equal = report_view_refresh_plan(Some(20), 30, 10, false, Some("active"));
    let explicit = report_view_refresh_plan(Some(20), 29, 10, true, Some("active"));
    let initial = report_view_refresh_plan(None, 29, 10, false, None);
    assert(!fresh.stale && (fresh.action matches ViewRefreshAction::ReadActive(id) && id@ == "active"@) // checks report_view_refresh_plan_rule as report_view_refresh_plan with retained_report_view_client::latest_refresh_uses_inclusive_age_and_prefers_an_explicit_request in retained_report_view_boundary::retained_refresh_respects_ready_evidence_and_active_races
        && equal.stale && equal.action is Enqueue && !explicit.stale && explicit.action is Enqueue
        && !initial.stale && initial.action is Enqueue);
}

pub fn completed_refresh_without_a_pointer_time_reads_the_committed_receipt() {
    let completed = report_view_completion_read(&ReportStatus::Ready, None);
    let already_bound = report_view_completion_read(&ReportStatus::Ready, Some(4));
    let pending = report_view_completion_read(&ReportStatus::Pending, None);
    assert(completed && !already_bound && !pending); // checks report_view_completion_read_rule as report_view_completion_read with retained_report_view_client::completed_refresh_without_a_pointer_time_reads_the_committed_receipt in retained_report_view_boundary::retained_refresh_respects_ready_evidence_and_active_races
}

}
