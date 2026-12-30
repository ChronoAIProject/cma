use cma_usage::{
    report_finish::{
        complete_report, ordinary_job_write, pointer_fence, pointer_write, previous_view_write,
        report_finish_counts, report_finish_lifetime, report_finish_plan, retained_job_write,
    },
    sandbox_metrics::{Range, Report, ReportQuery, ReportStatus, Scope},
};
use mongodb::bson::{doc, Bson};

pub(super) fn report_fixture() -> Report {
    Report {
        schema_version: 1,
        report_id: "fixture-report".into(),
        status: ReportStatus::Pending,
        report_complete: false,
        scope: Scope {
            principal: "fixture-owner".into(),
            admin: false,
        },
        query: ReportQuery {
            from: 0,
            to: 120,
            step_seconds: 60,
            filters: Default::default(),
        },
        as_of: 180,
        measurement_cutoff: 120,
        effective_range: Range { from: 0, to: 120 },
        expires_at: 300,
        allocation_watermark: String::new(),
        mapping_revision: 0,
        available_from: None,
        tracking_started_at: None,
        warnings: vec![],
        source_health: "complete".into(),
        summary: None,
        poll_url: String::new(),
        retry_after_seconds: 0,
    }
}

#[test]
fn report_finish_preserves_exact_terminal_writes() {
    let mut report = report_fixture();
    assert!(report_finish_counts(2, 2, 6, Some(2), Some(6)));
    assert!(!report_finish_counts(2, 2, 5, Some(2), Some(5)));
    assert!(!report_finish_counts(2, 2, 6, Some(1), Some(6)));
    assert!(!report_finish_counts(2, 2, 6, Some(2), None));
    assert!(report_finish_lifetime(300, 300, 299));
    assert!(!report_finish_lifetime(300, 300, 300));
    assert!(!report_finish_lifetime(300, 301, 299));

    let retained = report_finish_plan(Some((300, 180)), true);
    complete_report(&mut report, &retained);
    assert_eq!(report.status, ReportStatus::Ready);
    assert!(report.report_complete);
    let update = retained_job_write(&report, 180, &retained).unwrap();
    let set = update[0].get_document("$set").unwrap();
    let record = set
        .get_document("record")
        .unwrap()
        .get_document("$literal")
        .unwrap();
    assert_eq!(record.get_str("status").unwrap(), "ready");
    assert!(record.get_bool("report_complete").unwrap());
    assert_eq!(set.get_str("state").unwrap(), "view_ready");
    assert_eq!(set.get_i64("lease_until").unwrap(), 0);
    assert_eq!(set.get_str("reserved_bytes").unwrap(), "$bytes");
    assert_eq!(set.get_i64("generated_at").unwrap(), 180);
    assert_eq!(set.get_i64("retire_after").unwrap(), 300);

    assert_eq!(
        pointer_fence("view", 7, "fixture-report"),
        doc! {
            "_id":"view","kind":"retained_view_v1","revision":7_i64,"active_id":"fixture-report",
        }
    );
    assert_eq!(
        pointer_write(&retained, &report, 9, 180),
        doc! {
            "$set":{"latest_id":"fixture-report","latest_generation":9_i64,"latest_retain_until":300_i64,"generated_at":180_i64},
            "$unset":{"active_id":""},
        }
    );
    assert_eq!(
        previous_view_write("old-report", 210),
        (
            doc! {"_id":"old-report","kind":"retained_view_v1","state":"view_ready"},
            doc! {"$set":{"retire_after":210_i64}},
        )
    );

    let failed = report_finish_plan(Some((300, 180)), false);
    assert_eq!(
        pointer_write(&failed, &report, 9, 180),
        doc! {"$unset":{"active_id":""}}
    );
    let update = retained_job_write(&report, 180, &failed).unwrap();
    let set = update[0].get_document("$set").unwrap();
    assert_eq!(set.get_str("state").unwrap(), "view_failed");
    assert_eq!(set.get_i64("retire_after").unwrap(), 180);

    let ordinary = report_finish_plan(None, false);
    complete_report(&mut report, &ordinary);
    assert_eq!(report.status, ReportStatus::Failed);
    assert!(!report.report_complete);
    let update = ordinary_job_write(&report, &ordinary).unwrap();
    let set = update[0].get_document("$set").unwrap();
    assert_eq!(set.get_str("state").unwrap(), "failed");
    assert_eq!(set.get_str("reserved_bytes").unwrap(), "$bytes");
    assert_eq!(set.get_i64("logical_expires_at").unwrap(), 300);
    assert_eq!(set.get("expires_at"), Some(&Bson::Null));
}
