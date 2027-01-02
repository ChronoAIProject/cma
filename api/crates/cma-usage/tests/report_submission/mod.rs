use cma_usage::{
    report_submission_rules::{
        completion_action, retry_submission, wait_for_submission, CompletionAction, CompletionEvent,
    },
    sandbox_metrics::{Filters, MetricsError, Report, ReportQuery, ReportStatus, Scope},
    ReportNotifications,
};
use std::{cell::Cell, time::Duration};
use tokio::time::Instant;

#[test]
fn keeps_admission_and_completion_precedence() {
    assert_eq!(
        retry_submission(Some(&MetricsError::Unavailable), 0),
        Some(25)
    );
    assert_eq!(
        retry_submission(Some(&MetricsError::Unavailable), 1),
        Some(50)
    );
    assert_eq!(retry_submission(Some(&MetricsError::Unavailable), 2), None);
    assert_eq!(retry_submission(Some(&MetricsError::NotFound), 0), None);
    assert_eq!(retry_submission(None, 0), None);

    assert!(wait_for_submission(true, 1));
    assert!(!wait_for_submission(true, 0));
    assert!(!wait_for_submission(false, 1));

    assert!(matches!(
        completion_action(CompletionEvent::Report("other"), "expected"),
        CompletionAction::Wait
    ));
    assert!(matches!(
        completion_action(CompletionEvent::Report("expected"), "expected"),
        CompletionAction::Read
    ));
    assert!(matches!(
        completion_action(CompletionEvent::Lagged, "expected"),
        CompletionAction::Read
    ));
    assert!(matches!(
        completion_action(CompletionEvent::ProbeDeadline, "expected"),
        CompletionAction::Read
    ));
    assert!(matches!(
        completion_action(CompletionEvent::Closed, "expected"),
        CompletionAction::Unavailable
    ));
}

#[tokio::test(start_paused = true)]
async fn subscribes_before_admission_and_reads_only_the_retained_report() {
    let notifications = ReportNotifications::default();
    let _worker = notifications.report_work();
    let started = Instant::now();
    let attempts = Cell::new(0);
    let scope = Scope {
        principal: "fixture-owner".into(),
        admin: false,
    };
    let query = ReportQuery {
        from: 1500,
        to: 1560,
        step_seconds: 60,
        filters: Filters::default(),
    };
    let at = 1800;
    let pending = Report {
        schema_version: 1,
        report_id: "umr_fixture".into(),
        status: ReportStatus::Pending,
        report_complete: false,
        scope: scope.clone(),
        query: query.clone(),
        as_of: at,
        measurement_cutoff: 1710,
        effective_range: query.range(),
        expires_at: 2400,
        allocation_watermark: String::new(),
        mapping_revision: 0,
        available_from: None,
        tracking_started_at: None,
        warnings: Vec::new(),
        source_health: "pending".into(),
        summary: None,
        poll_url: "/api/v1/usage/metrics/reports/umr_fixture".into(),
        retry_after_seconds: 2,
    };
    let report = notifications
        .submit_with_completion(
            scope.clone(),
            query.clone(),
            at,
            |received_scope, received_query, received_at| {
                assert_eq!(received_scope, scope);
                assert_eq!(received_query, query);
                assert_eq!(received_at, at);
                let attempt = attempts.get();
                attempts.set(attempt + 1);
                let result = match attempt {
                    0 | 1 => Err(MetricsError::Unavailable),
                    2 => {
                        notifications.finished("umr_foreign");
                        notifications.finished(&pending.report_id);
                        Ok(pending.clone())
                    }
                    _ => panic!("unexpected extra admission attempt"),
                };
                std::future::ready(result)
            },
            |received_scope, report_id| {
                assert_eq!(received_scope, scope);
                assert_eq!(report_id, "umr_fixture");
                assert_eq!(started.elapsed(), Duration::from_millis(75));
                std::future::ready(Ok(Report {
                    status: ReportStatus::Ready,
                    report_complete: true,
                    ..pending.clone()
                }))
            },
        )
        .await
        .unwrap();

    assert_eq!(attempts.get(), 3);
    assert_eq!(report.report_id, "umr_fixture");
    assert_eq!(report.status, ReportStatus::Ready);
    assert!(report.report_complete);
}
