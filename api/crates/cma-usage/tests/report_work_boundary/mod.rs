use cma_usage::{
    report_work::{report_claim_filter, row_document_with_status, ReportLease, ViewLease},
    report_work_rules::{
        report_chunk_add, report_chunk_admitted, report_chunk_writes, report_claim_cleanup,
        report_finish_plan, report_pressure_deferral, ReportCleanupFamily,
    },
    sandbox_metrics::{
        Aggregate, Filters, Measured, Measurement, Metric, Owner, Report, ReportQuery,
        ReportStatus, Row, Scope, UsageLifecycleAvailability, UsageMetricLifecycle,
    },
};
use mongodb::bson::{doc, Bson};

fn report() -> Report {
    let query = ReportQuery {
        from: 1500,
        to: 1560,
        step_seconds: 60,
        filters: Filters::default(),
    };
    Report {
        schema_version: 1,
        report_id: "report-a".into(),
        status: ReportStatus::Pending,
        report_complete: false,
        scope: Scope {
            principal: "owner-a".into(),
            admin: false,
        },
        effective_range: query.range(),
        query,
        as_of: 1800,
        expires_at: 2400,
        measurement_cutoff: 1680,
        allocation_watermark: String::new(),
        mapping_revision: 0,
        available_from: None,
        tracking_started_at: None,
        warnings: Vec::new(),
        source_health: "pending".into(),
        summary: None,
        poll_url: "/api/v1/usage/metrics/reports/report-a".into(),
        retry_after_seconds: 2,
    }
}

#[test]
fn report_claim_filter_honors_distinct_states_and_clock_edges() {
    let (claim, filter) = report_claim_filter(83);
    assert_eq!((claim.slot_seconds, claim.generation_step), (70, 1));
    assert_eq!(
        filter,
        doc! {"logical_expires_at":{"$gt":83_i64},"$or":[
            {"state":"pending"}, {"state":"running","lease_until":{"$lte":83_i64}},
            {"kind":"retained_view_v1","state":"view_pending"},
            {"kind":"retained_view_v1","state":"view_running","lease_until":{"$lte":83_i64}}
        ]}
    );
}

#[test]
fn report_claim_cleanup_only_removes_the_present_projection_after_children() {
    use ReportCleanupFamily::*;
    assert!(matches!(
        report_claim_cleanup(false),
        [Some(Rows), Some(Charts), None]
    ));
    assert!(matches!(
        report_claim_cleanup(true),
        [Some(Rows), Some(Charts), Some(Projection)]
    ));
}

#[test]
fn report_lease_fence_preserves_worker_and_both_strict_server_deadlines() {
    let mut lease = ReportLease {
        report: report(),
        holder: "holder-a".into(),
        generation: 9,
        slot: "report:0".into(),
        view: None,
    };
    let now = doc! {"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000_i64]}};
    let mut expected = doc! {"_id":"report-a","generation":9_i64,"lease_holder":"holder-a","state":"running",
    "$expr":{"$and":[{"$gt":["$lease_until",now.clone()]}, {"$gt":["$logical_expires_at",now]}]}};
    assert_eq!(lease.fence(), expected);
    lease.view = Some(ViewLease {
        key: "view-a".into(),
        revision: 3,
    });
    expected.insert("state", "view_running");
    assert_eq!(lease.fence(), expected);
}

#[test]
fn report_chunk_keeps_original_signed_limit_and_nonempty_inserts() {
    assert_eq!(report_chunk_add(91, 9), Some(100));
    assert_eq!(report_chunk_add(i64::MAX, 1), None);
    assert!(report_chunk_admitted(100, 100));
    assert!(!report_chunk_admitted(101, 100));
    let rows = report_chunk_writes(15, 100, 3, 0);
    assert_eq!(
        (
            rows.room,
            rows.rows,
            rows.charts,
            rows.insert_rows,
            rows.insert_charts
        ),
        (85, 3, 0, true, false)
    );
    let charts = report_chunk_writes(100, 100, 0, 9);
    assert_eq!(
        (
            charts.room,
            charts.rows,
            charts.charts,
            charts.insert_rows,
            charts.insert_charts
        ),
        (0, 0, 9, false, true)
    );
}

#[test]
fn report_pressure_and_terminal_plans_preserve_the_existing_paths() {
    let first = report_pressure_deferral(1).unwrap();
    assert_eq!(
        (
            first.recent_seconds,
            first.continuation_seconds,
            first.retry_seconds
        ),
        (30, 70, 5)
    );
    assert!(report_pressure_deferral(2).is_none());
    let retained = report_finish_plan(false, Some(86_400));
    assert_eq!(
        (
            retained.report_status,
            retained.complete,
            retained.ordinary_state,
            retained.retained_expiry
        ),
        (ReportStatus::Failed, false, "failed", Some(86_400))
    );
    let ordinary = report_finish_plan(true, None);
    assert_eq!(
        (
            ordinary.report_status,
            ordinary.complete,
            ordinary.ordinary_state,
            ordinary.retained_expiry
        ),
        (ReportStatus::Ready, true, "ready", None)
    );
}

#[test]
fn report_retained_bson_drops_lifecycle_and_keeps_original_sort_values() {
    let empty = Aggregate::default();
    let mut row = Row {
        sandbox_id: "sandbox-a".into(),
        name: "Résumé".into(),
        status: "stored".into(),
        owner: Owner {
            subject: "owner-a".into(),
            display_name: None,
        },
        lifecycle: Some(UsageMetricLifecycle {
            availability: UsageLifecycleAvailability::Authoritative,
            status: Some("paused".into()),
            operation_purpose: None,
            parked_runtime_update: Some(true),
        }),
        runtime_version: None,
        agent_count: 0,
        last_activity_at: Some(31),
        allocation: Default::default(),
        allocated_period: Default::default(),
        measured: Measured {
            cpu: Measurement::project(&empty, Metric::Cpu, 0, false, 0.0),
            memory: Measurement::project(&empty, Metric::Memory, 0, false, 0.0),
            disk: Measurement::project(&empty, Metric::Disk, 0, false, 0.0),
        },
        billing: Default::default(),
        shared_sandbox_usage: false,
    };
    row.measured.cpu.mean = Some(12.5);
    row.measured.disk.latest = Some(30.0);
    row.allocated_period.cpu_core_hours = -0.0;
    row.allocated_period.memory_gib_hours = f64::NAN;
    row.allocated_period.disk_gib_hours = 6.0;
    let stored = row_document_with_status(&report(), &row, Some("requested")).unwrap();
    assert_eq!(stored.get_str("_id").unwrap(), "report-a:sandbox-a");
    assert_eq!(stored.get_str("owner").unwrap(), "owner-a");
    assert_eq!(stored.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(
        stored
            .get_datetime("expires_at")
            .unwrap()
            .timestamp_millis(),
        2_460_000
    );
    assert!(!stored
        .get_document("record")
        .unwrap()
        .contains_key("lifecycle"));
    assert!(row.lifecycle.is_some());
    let sorts = stored.get_document("sorts").unwrap();
    assert_eq!(
        sorts,
        &doc! {"name":"résumé","owner":"owner-a","status":"requested","last_activity_at":31_i64,
        "cpu_mean_cores":12.5,"memory_mean_bytes":Bson::Null,"disk_latest_bytes":30.0,
        "allocated_cpu_core_hours":-0.0,"allocated_memory_gib_hours":Bson::Null,"allocated_disk_gib_hours":6.0}
    );
    assert_eq!(
        sorts.get_f64("allocated_cpu_core_hours").unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
    let nulls = stored.get_document("nulls").unwrap();
    assert_eq!(
        nulls
            .iter()
            .filter(|(_, value)| **value == Bson::Boolean(true))
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        ["memory_mean_bytes", "allocated_memory_gib_hours"]
    );
    let fallback = row_document_with_status(&report(), &row, None).unwrap();
    assert_eq!(
        fallback
            .get_document("sorts")
            .unwrap()
            .get_str("status")
            .unwrap(),
        "failed"
    );
}
