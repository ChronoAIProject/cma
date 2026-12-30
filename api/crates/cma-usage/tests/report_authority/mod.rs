use cma_usage::report_authority_rules::{
    on_demand_identity, on_demand_job, on_demand_view, receipt_owner_matches, JobStatus,
    OnDemandJob,
};
use cma_usage::sandbox_metrics::ReportStatus;

#[test]
fn receipt_requires_exact_live_owner() {
    assert!(receipt_owner_matches("owner-é", None));
    assert!(receipt_owner_matches("owner-é", Some(Some("owner-é"))));
    assert!(!receipt_owner_matches("owner-é", Some(None)));
    assert!(!receipt_owner_matches("owner-é", Some(Some("owner-e"))));
}

#[test]
fn on_demand_requires_matching_ordinary_identity() {
    let matches = |query, principal, admin, kind| {
        on_demand_identity(query, "owner", false, principal, admin, kind)
    };
    assert!(matches(true, Some("owner"), Some(false), false));
    assert!(!matches(true, Some("owner"), Some(false), true));
    assert!(!matches(false, Some("owner"), Some(false), false));
    assert!(!matches(true, Some("other"), Some(false), false));
    assert!(!matches(true, None, Some(false), false));
    assert!(!matches(true, Some("owner"), Some(true), false));
    assert!(!matches(true, Some("owner"), None, false));
}

#[test]
fn on_demand_job_preserves_pending_and_expiry_order() {
    let pending = JobStatus::from(&ReportStatus::Pending);
    let ready = JobStatus::from(&ReportStatus::Ready);
    let failed = JobStatus::from(&ReportStatus::Failed);
    assert!(matches!(
        on_demand_job(true, 91, 90, pending, true),
        OnDemandJob::Reuse
    ));
    assert!(matches!(
        on_demand_job(true, 91, 90, ready, false),
        OnDemandJob::Reuse
    ));
    assert!(matches!(
        on_demand_job(true, 91, 90, ready, true),
        OnDemandJob::Start
    ));
    assert!(matches!(
        on_demand_job(true, 91, 90, failed, true),
        OnDemandJob::Start
    ));
    assert!(matches!(
        on_demand_job(true, 91, 90, failed, false),
        OnDemandJob::Unavailable
    ));
    assert!(matches!(
        on_demand_job(true, 90, 90, failed, false),
        OnDemandJob::Start
    ));
    assert!(matches!(
        on_demand_job(false, 89, 90, ready, true),
        OnDemandJob::Unavailable
    ));
}

#[test]
fn on_demand_view_uses_completion_time_and_exact_staleness() {
    let boundary = on_demand_view(JobStatus::Ready, 100, 60, 50, 10).unwrap();
    assert_eq!(boundary.generated_at, Some(40));
    assert!(boundary.stale);
    assert_eq!(boundary.retry_after_seconds, 0);
    assert!(
        !on_demand_view(JobStatus::Ready, 100, 60, 49, 10)
            .unwrap()
            .stale
    );
    assert!(
        !on_demand_view(JobStatus::Ready, 100, 60, 0, 10)
            .unwrap()
            .stale
    );
    assert!(on_demand_view(JobStatus::Ready, 59, 60, 50, 10).is_none());
    assert!(on_demand_view(JobStatus::Failed, 100, 60, 50, 10).is_none());
    let pending = on_demand_view(JobStatus::Pending, 1, 60, 50, 10).unwrap();
    assert_eq!(pending.generated_at, None);
    assert!(!pending.stale);
    assert_eq!(pending.retry_after_seconds, 2);
}
