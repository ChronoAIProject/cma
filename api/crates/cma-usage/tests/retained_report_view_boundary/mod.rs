use cma_usage::{
    report_read_rules::*,
    sandbox_metrics::{MetricsError, ReportStatus},
};

#[test]
fn retained_route_and_pointer_use_the_original_policy_and_tags() {
    assert!(matches!(
        report_retained_route(false, true),
        RetainedViewRoute::Disabled
    ));
    assert!(matches!(
        report_retained_route(true, false),
        RetainedViewRoute::OnDemand
    ));
    assert!(matches!(
        report_retained_route(true, true),
        RetainedViewRoute::Retained
    ));
    assert!(matches!(
        report_latest_pointer(Some(Some("ready")), Some(None), Some(5), 4),
        RetainedViewPointer::InvalidId
    ));
    assert!(matches!(
        report_latest_pointer(Some(Some("ready")), None, None, 4),
        RetainedViewPointer::InvalidRetention
    ));
    assert!(matches!(
        report_latest_pointer(Some(Some("ready")), None, Some(4), 4),
        RetainedViewPointer::Expired
    ));
    assert!(matches!(
        report_latest_pointer(Some(Some("ready")), None, Some(5), 4),
        RetainedViewPointer::Latest("ready")
    ));
    assert!(matches!(
        report_retained_candidate(false, &ReportStatus::Pending),
        RetainedCandidate::Refuse
    ));
    assert!(matches!(
        report_retained_candidate(true, &ReportStatus::Ready),
        RetainedCandidate::Retry(2)
    ));
    assert!(matches!(
        report_retained_candidate(true, &ReportStatus::Pending),
        RetainedCandidate::CheckSelection
    ));
    assert!(report_view_selection_result(Ok(true)).is_ok());
    assert!(matches!(
        report_view_selection_result(Ok(false)),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        report_view_selection_result(Err(MetricsError::Forbidden)),
        Err(MetricsError::Forbidden)
    ));
}

#[test]
fn retained_namespace_requires_the_exact_generation_and_time() {
    assert!(matches!(
        report_namespace_time(5, Some(5), Some(7), Some(7)),
        RetainedNamespaceTime::Generated(7)
    ));
    assert!(matches!(
        report_namespace_time(5, Some(6), None, Some(7)),
        RetainedNamespaceTime::GenerationMismatch
    ));
    assert!(matches!(
        report_namespace_time(5, Some(5), None, Some(7)),
        RetainedNamespaceTime::InvalidPointerTime
    ));
    assert!(matches!(
        report_namespace_time(5, Some(5), Some(7), Some(8)),
        RetainedNamespaceTime::TimeMismatch
    ));
    assert!(matches!(report_view_completion_time(Some(7)), Ok(7)));
    assert!(matches!(
        report_view_completion_time(Some(-1)),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        report_view_completion_time(None),
        Err(MetricsError::Unavailable)
    ));
}

#[test]
fn retained_refresh_respects_ready_evidence_and_active_races() {
    let fresh = report_view_refresh_plan(Some(20), 29, 10, false, Some("active"));
    assert!(!fresh.stale && matches!(fresh.action, ViewRefreshAction::ReadActive("active")));
    let cutoff = report_view_refresh_plan(Some(20), 30, 10, false, Some("active"));
    assert!(cutoff.stale && matches!(cutoff.action, ViewRefreshAction::Enqueue));
    let forced = report_view_refresh_plan(Some(20), 29, 10, true, Some("active"));
    assert!(!forced.stale && matches!(forced.action, ViewRefreshAction::Enqueue));
    assert!(matches!(
        report_enqueue_refresh(true, Err(MetricsError::Busy)),
        Ok(RetainedEnqueueAction::Defer(30))
    ));
    assert!(matches!(
        report_enqueue_refresh(false, Err(MetricsError::Busy)),
        Err(MetricsError::Busy)
    ));
    assert!(matches!(
        report_active_refresh_error(MetricsError::Expired),
        Ok(2)
    ));
    assert!(matches!(
        report_active_refresh_error(MetricsError::Forbidden),
        Err(MetricsError::Forbidden)
    ));
    assert!(report_view_completion_read(&ReportStatus::Ready, None));
    assert!(!report_view_completion_read(&ReportStatus::Ready, Some(20)));
}
