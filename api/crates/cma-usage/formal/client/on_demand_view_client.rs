use cma_usage::{
    on_demand_view_rules::*,
    sandbox_metrics::{MetricsError, RefreshState, ReportStatus},
};
use vstd::prelude::*;

verus! {

pub fn stable_view_key_uses_the_original_selection_and_namespace() {
    let key = on_demand_key("retained-query");
    assert(key.field@ == "query_hash"@ && key.prefix@ == "on-demand:"@ && key.selection@ == "retained-query"@); // checks on_demand_key_rule as on_demand_key with on_demand_view_client::stable_view_key_uses_the_original_selection_and_namespace in on_demand_view_boundary::ordinary_view_key_preserves_selection_bytes_and_namespace
}

pub fn retained_job_authority_precedes_expiry_and_refresh() {
    let mismatch = OnDemandRetained {
        query_match: Ok(true), principal: Some("person"), admin: Some(true), has_kind: false,
        status: &ReportStatus::Ready, expires_at: 20,
    };
    let wrong_admission = on_demand_job("person", false, mismatch, 30, true);
    let pending = OnDemandRetained {
        query_match: Ok(true), principal: Some("person"), admin: Some(false), has_kind: false,
        status: &ReportStatus::Pending, expires_at: 40,
    };
    let reuse = on_demand_job("person", false, pending, 30, true);
    let failed = OnDemandRetained {
        query_match: Ok(true), principal: Some("person"), admin: Some(false), has_kind: false,
        status: &ReportStatus::Failed, expires_at: 40,
    };
    let refusal = on_demand_job("person", false, failed, 30, false);
    let expired = OnDemandRetained {
        query_match: Ok(true), principal: Some("person"), admin: Some(false), has_kind: false,
        status: &ReportStatus::Failed, expires_at: 30,
    };
    let start = on_demand_job("person", false, expired, 30, false);
    let key_error = OnDemandRetained {
        query_match: Err(MetricsError::Busy), principal: None, admin: None, has_kind: true,
        status: &ReportStatus::Pending, expires_at: 0,
    };
    let same_error = on_demand_job("person", true, key_error, 30, true);
    assert(wrong_admission == Err(MetricsError::Unavailable) && reuse == Ok(OnDemandJob::Reuse) // checks on_demand_job_rule as on_demand_job with on_demand_view_client::retained_job_authority_precedes_expiry_and_refresh in on_demand_view_boundary::ordinary_view_reuse_requires_current_identity_and_exact_refresh_intent
        && refusal == Err(MetricsError::Unavailable) && start == Ok(OnDemandJob::Start)
        && same_error == Err(MetricsError::Busy));
}

pub fn retry_only_unavailable_for_twenty_five_and_fifty_milliseconds() {
    let initial = on_demand_retry(0, &MetricsError::Unavailable);
    let next = on_demand_retry(1, &MetricsError::Unavailable);
    let final_attempt = on_demand_retry(2, &MetricsError::Unavailable);
    let busy = on_demand_retry(0, &MetricsError::Busy);
    assert(initial == Some(25) && next == Some(50) && final_attempt.is_none() && busy.is_none()); // checks on_demand_retry_rule as on_demand_retry with on_demand_view_client::retry_only_unavailable_for_twenty_five_and_fifty_milliseconds in on_demand_view_boundary::ordinary_view_retry_is_limited_to_two_unavailable_attempts
}

pub fn view_shows_only_completed_time_or_the_original_pending_report_id() {
    let pending = on_demand_presentation(&ReportStatus::Pending, 800, 630, 30, "pending-id");
    let ready = on_demand_presentation(&ReportStatus::Ready, 1_200, 630, 30, "ready-id");
    let future = on_demand_presentation(&ReportStatus::Ready, 1_200, 599, 1, "ready-id");
    let expired = on_demand_presentation(&ReportStatus::Ready, 599, 630, 30, "ready-id");
    let failed = on_demand_presentation(&ReportStatus::Failed, 800, 630, 30, "failed-id");
    assert((pending matches Ok(view) && view.completed_at.is_none() && !view.stale // checks on_demand_presentation_rule as on_demand_presentation with on_demand_view_client::view_shows_only_completed_time_or_the_original_pending_report_id in on_demand_view_boundary::ordinary_view_preserves_completed_time_and_pending_report_id
        && view.state is Pending && view.report_id == Some("pending-id") && view.retry_after_seconds == 2)
        && (ready matches Ok(view) && view.completed_at == Some(600) && view.stale
            && view.state is Idle && view.report_id.is_none() && view.retry_after_seconds == 0)
        && (future matches Ok(view) && !view.stale)
        && expired == Err(MetricsError::Unavailable) && failed == Err(MetricsError::Unavailable));
}

}
