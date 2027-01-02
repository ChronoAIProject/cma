use cma_usage::{
    on_demand_view_rules::*,
    sandbox_metrics::{MetricsError, RefreshState, ReportStatus},
};

#[test]
fn ordinary_view_key_preserves_selection_bytes_and_namespace() {
    let key = on_demand_key("usage-view:fixture");
    assert_eq!(
        (key.field, key.prefix, key.selection),
        ("query_hash", "on-demand:", "usage-view:fixture")
    );
}

#[test]
fn ordinary_view_reuse_requires_current_identity_and_exact_refresh_intent() {
    let ready = ReportStatus::Ready;
    let pending = ReportStatus::Pending;
    let failed = ReportStatus::Failed;
    let prior = |status, expires_at| OnDemandRetained {
        query_match: Ok(true),
        principal: Some("person"),
        admin: Some(false),
        has_kind: false,
        status,
        expires_at,
    };
    assert!(matches!(
        on_demand_job("person", false, prior(&pending, 31), 30, true),
        Ok(OnDemandJob::Reuse)
    ));
    assert!(matches!(
        on_demand_job("person", false, prior(&ready, 31), 30, false),
        Ok(OnDemandJob::Reuse)
    ));
    assert!(matches!(
        on_demand_job("person", false, prior(&ready, 31), 30, true),
        Ok(OnDemandJob::Start)
    ));
    assert!(matches!(
        on_demand_job("person", false, prior(&failed, 31), 30, false),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        on_demand_job("person", false, prior(&failed, 31), 30, true),
        Ok(OnDemandJob::Start)
    ));
    assert!(matches!(
        on_demand_job("person", false, prior(&failed, 30), 30, false),
        Ok(OnDemandJob::Start)
    ));
    assert!(matches!(
        on_demand_job("other", false, prior(&ready, 29), 30, true),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        on_demand_job("person", true, prior(&ready, 29), 30, true),
        Err(MetricsError::Unavailable)
    ));
    let mut retained = prior(&ready, 30);
    retained.has_kind = true;
    assert!(matches!(
        on_demand_job("person", false, retained, 30, false),
        Err(MetricsError::Unavailable)
    ));
    let mut malformed = prior(&ready, 30);
    malformed.query_match = Err(MetricsError::Busy);
    assert!(matches!(
        on_demand_job("person", false, malformed, 30, false),
        Err(MetricsError::Busy)
    ));
}

#[test]
fn ordinary_view_retry_is_limited_to_two_unavailable_attempts() {
    assert_eq!(ON_DEMAND_ATTEMPTS, 3);
    assert_eq!(on_demand_retry(0, &MetricsError::Unavailable), Some(25));
    assert_eq!(on_demand_retry(1, &MetricsError::Unavailable), Some(50));
    assert_eq!(on_demand_retry(2, &MetricsError::Unavailable), None);
    assert_eq!(on_demand_retry(0, &MetricsError::Busy), None);
}

#[test]
fn ordinary_view_preserves_completed_time_and_pending_report_id() {
    let pending =
        on_demand_presentation(&ReportStatus::Pending, 900, 630, 30, "pending-id").unwrap();
    assert_eq!(
        (
            pending.completed_at,
            pending.stale,
            pending.state,
            pending.report_id,
            pending.retry_after_seconds
        ),
        (None, false, RefreshState::Pending, Some("pending-id"), 2)
    );
    let ready = on_demand_presentation(&ReportStatus::Ready, 1_200, 630, 30, "ready-id").unwrap();
    assert_eq!(
        (
            ready.completed_at,
            ready.stale,
            ready.state,
            ready.report_id,
            ready.retry_after_seconds
        ),
        (Some(600), true, RefreshState::Idle, None, 0)
    );
    assert!(
        !on_demand_presentation(&ReportStatus::Ready, 1_200, 599, 1, "ready-id")
            .unwrap()
            .stale
    );
    assert!(matches!(
        on_demand_presentation(&ReportStatus::Ready, 599, 630, 30, "ready-id"),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        on_demand_presentation(&ReportStatus::Failed, 900, 630, 30, "failed-id"),
        Err(MetricsError::Unavailable)
    ));
}
