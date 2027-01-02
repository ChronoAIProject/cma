use cma_usage::{
    report_view_admission::check_view_pointer,
    report_view_admission_rules::*,
    sandbox_metrics::{MetricsError, Scope},
};
use mongodb::bson::doc;

#[test]
fn view_admission_keeps_exact_custody_and_capacity() {
    let scope = Scope {
        principal: "fixture-owner".into(),
        admin: false,
    };
    let pointer = doc! {
        "document_schema_version":1_i64,"kind":"retained_view_v1",
        "principal":"fixture-owner","admin":false,
    };
    assert!(check_view_pointer(&pointer, 1, &scope).is_ok());
    assert!(matches!(
        check_view_pointer(&pointer, 2, &scope),
        Err(MetricsError::Unavailable)
    ));
    for changes in [
        doc! {"kind":"unknown"},
        doc! {"principal":"Fixture-owner"},
        doc! {"admin":true},
        doc! {"document_schema_version":1_i32},
    ] {
        let mut changed = pointer.clone();
        changed.extend(changes);
        assert!(matches!(
            check_view_pointer(&changed, 1, &scope),
            Err(MetricsError::Unavailable)
        ));
    }

    assert!(report_view_capacity(ViewCapacity::Pointers, 63, 7));
    assert!(!report_view_capacity(ViewCapacity::Pointers, 64, 7));
    assert!(!report_view_capacity(ViewCapacity::Pointers, 63, 8));
    assert!(report_view_capacity(ViewCapacity::Jobs, 511, 63));
    assert!(!report_view_capacity(ViewCapacity::Jobs, 512, 63));
    assert!(!report_view_capacity(ViewCapacity::Jobs, 511, 64));

    assert!(report_reservation_room(90, 100, 10));
    assert!(!report_reservation_room(91, 100, 10));
    assert!(!report_reservation_room(i64::MAX, i64::MAX, 1));
    assert_eq!(report_view_revision(None), Some(1));
    assert_eq!(report_view_revision(Some(i64::MAX - 1)), Some(i64::MAX));
    assert_eq!(report_view_revision(Some(i64::MAX)), None);
    assert!(matches!(active_view(None), ActiveView::NoJob));
    assert!(matches!(active_view(Some(None)), ActiveView::Malformed));
    assert!(matches!(
        active_view(Some(Some("view-1"))),
        ActiveView::Job("view-1")
    ));
    assert_eq!(view_expires(100, 31), Some(131));
    assert_eq!(view_expires(u64::MAX, 1), None);
    assert_eq!(pointer_expires(120), Some(86_520));
    assert_eq!(pointer_expires(u64::MAX), None);
    assert_eq!(view_poll_prefix(true), "/api/v1/admin/usage/metrics");
    assert_eq!(view_poll_prefix(false), "/api/v1/usage/metrics");
    assert!(view_queue_room(4, 5));
    assert!(!view_queue_room(5, 5));
    assert_eq!(view_cutoff(120, 90), 30);
    assert_eq!(view_cutoff(89, 90), 0);
    assert!(view_scope_matches("owner", false, "owner", false));
    assert!(!view_scope_matches("owner", false, "owner", true));
    assert!(!view_key_matches("selection-1", "Selection-1"));
    assert!(view_window_matches(Some(60), 101, 161));
    assert!(!view_window_matches(Some(60), 101, 160));
    let write = view_write(
        "view-key",
        19,
        "view-1",
        ("fixture-owner", false),
        120,
        240,
        512,
    );
    assert_eq!(
        (write.key, write.job_id, write.principal),
        ("view-key", "view-1", "fixture-owner")
    );
    assert_eq!((write.revision, write.admin), (19, false));
    assert_eq!(
        (write.created_at, write.retain_until, write.reserved_bytes),
        (120, 240, 512)
    );
}

#[test]
fn active_view_reuse_keeps_scope_query_and_rolling_width() {
    use cma_usage::sandbox_metrics::{Report, ReportStatus, ViewInput, ViewWindow};

    let at = 1_800_000_000;
    let first = ViewInput::default().validate(at).unwrap();
    let later = ViewInput::default().validate(at + 60).unwrap();
    let scope = Scope {
        principal: "fixture-owner".into(),
        admin: false,
    };
    let mut report = Report {
        schema_version: 1,
        report_id: "umr_fixture".into(),
        status: ReportStatus::Pending,
        report_complete: false,
        scope: scope.clone(),
        effective_range: first.query.effective_range(at),
        query: first.query.clone(),
        as_of: at,
        measurement_cutoff: at - 90,
        expires_at: at + 3600,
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
    assert!(later.matches(&scope, &report).unwrap());
    report.scope.admin = true;
    assert!(!later.matches(&scope, &report).unwrap());
    report.scope.admin = false;
    report.query.step_seconds = 120;
    assert!(!later.matches(&scope, &report).unwrap());
    report.query.step_seconds = 60;
    report.query.from += 60;
    assert!(!later.matches(&scope, &report).unwrap());

    let custom = ViewInput {
        window: ViewWindow::Custom,
        from: Some(at - 600),
        to: Some(at),
        ..ViewInput::default()
    }
    .validate(at)
    .unwrap();
    report.query = custom.query.clone();
    assert!(custom.matches(&scope, &report).unwrap());
    report.query.from -= 60;
    assert!(!custom.matches(&scope, &report).unwrap());
}
