use cma_usage::report_projection_rules::{fleet_row_count, FleetRowFacts};

#[test]
fn live_samples_need_owner_newness_and_cutoff() {
    use cma_types::{SandboxId, SubjectId};
    use cma_usage::{
        metric_rollups::LiveReading,
        report_projection::{Accumulator, RowMetadata},
        sandbox_metrics::{Aggregate, Range, Report, ReportInput, ReportStatus, Scope},
        sandbox_usage::{Allocation, SandboxUsage},
    };

    let cutoff = 1_700_200_000;
    let start = cutoff - 120;
    let report = Report {
        schema_version: 1,
        report_id: "synthetic-report".into(),
        status: ReportStatus::Ready,
        report_complete: true,
        scope: Scope {
            principal: "owner".into(),
            admin: false,
        },
        query: ReportInput {
            from: Some(start),
            to: Some(cutoff - 60),
            step_seconds: Some(60),
            ..Default::default()
        }
        .validate(cutoff)
        .unwrap(),
        as_of: cutoff,
        measurement_cutoff: cutoff - 120,
        effective_range: Range {
            from: start,
            to: start,
        },
        expires_at: cutoff + 600,
        allocation_watermark: "fixture".into(),
        mapping_revision: 1,
        available_from: Some(start),
        tracking_started_at: Some(start),
        warnings: Vec::new(),
        source_health: "ok".into(),
        summary: None,
        poll_url: String::new(),
        retry_after_seconds: 0,
    };
    let state = SandboxUsage {
        sandbox_id: SandboxId("synthetic-sandbox".into()),
        owner: SubjectId("owner".into()),
        name: "fixture".into(),
        status: "active".into(),
        allocation: Allocation {
            running: true,
            cpu_millis: 1000,
            memory_mib: 1024,
            disk_gib: 1,
        },
        created_at: start,
        tracking_started_at: start,
        last_observed_at: cutoff,
        source_seq: 1,
        source_revision: 1,
        revision: 1,
        has_started: true,
        complete_lifecycle: true,
        totals: Default::default(),
    };
    let mut accumulator = Accumulator::default();
    accumulator.metrics[0] = Aggregate {
        latest: Some(1.0),
        observed_at: Some((cutoff - 10) as f64),
        ..Default::default()
    };
    for (owner, timestamp, expected) in [
        ("owner", cutoff, 2.0),
        ("foreign", cutoff, 1.0),
        ("owner", cutoff - 10, 1.0),
        ("owner", cutoff + 1, 1.0),
    ] {
        let reading = LiveReading {
            owner: owner.into(),
            observed_at: timestamp,
            metrics: [
                Aggregate {
                    latest: Some(2.0),
                    observed_at: Some(timestamp as f64),
                    ..Default::default()
                },
                Aggregate::default(),
                Aggregate::default(),
            ],
        };
        let row = accumulator.row(
            &state,
            Some(&reading),
            &report,
            RowMetadata {
                status: state.status.clone(),
                runtime_version: None,
                agent_count: 1,
                last_activity_at: None,
            },
        );
        assert_eq!(row.measured.cpu.latest, Some(expected));
    }
}

#[test]
fn all_three_metrics_contribute_to_exclusion() {
    let row = |cpu_incomplete, memory_incomplete, disk_incomplete| FleetRowFacts {
        stopped: false,
        cpu: false,
        memory: true,
        disk: false,
        cpu_incomplete,
        memory_incomplete,
        disk_incomplete,
    };
    for facts in [
        row(true, false, false),
        row(false, true, false),
        row(false, false, true),
    ] {
        let count = fleet_row_count(&facts);
        assert_eq!(count.running, 1);
        assert_eq!(count.excluded, 1);
        assert!(!count.covered_cpu);
        assert!(count.covered_memory);
        assert!(!count.covered_disk);
    }

    let mut stopped = row(false, false, false);
    stopped.stopped = true;
    let count = fleet_row_count(&stopped);
    assert_eq!(count.running, 0);
    assert_eq!(count.excluded, 0);
}

#[test]
fn report_buckets_keep_measured_or_expected_duration() {
    use cma_usage::{
        report_projection::Accumulator,
        sandbox_metrics::{Aggregate, Minute, Range, ReportInput},
    };

    let from = 1_700_199_960;
    let to = from + 60;
    let range = Range { from, to };
    let query = ReportInput {
        from: Some(from),
        to: Some(to),
        step_seconds: Some(60),
        ..Default::default()
    }
    .validate(to + 120)
    .unwrap();
    let minute = Minute {
        from,
        to,
        metrics: [
            Aggregate {
                covered_seconds: 1.0,
                ..Default::default()
            },
            Aggregate {
                expected_seconds: 1.0,
                ..Default::default()
            },
            Aggregate::default(),
        ],
    };
    let mut projection = Accumulator::default();
    projection.add(&[minute], &query, range);
    assert_eq!(projection.buckets[0][&from].covered_seconds, 1.0);
    assert_eq!(projection.buckets[1][&from].expected_seconds, 1.0);
    assert!(projection.buckets[2].is_empty());
}
