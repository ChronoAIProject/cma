use cma_usage::fleet_display::{
    fleet_display, fleet_incomplete, FleetDisplay, FleetEvidence, FleetSampleStatus,
};

#[test]
fn fresh_complete_and_stale_states_use_actual_evidence() {
    let mut evidence = FleetEvidence {
        running: true,
        disk: true,
        latest_present: true,
        timestamp_fresh: true,
        missing_latest_timestamp: false,
        incomplete_latest: false,
        unknown_mapping: false,
        coverage_incomplete: false,
        last_value_present: false,
        last_timestamp_present: false,
    };
    assert!(matches!(fleet_display(&evidence), FleetDisplay::LatestComplete));

    evidence.unknown_mapping = true;
    assert!(matches!(fleet_display(&evidence), FleetDisplay::LatestPartial));

    evidence.missing_latest_timestamp = true;
    assert!(matches!(fleet_display(&evidence), FleetDisplay::Unavailable));
    evidence.last_value_present = true;
    assert!(matches!(fleet_display(&evidence), FleetDisplay::Stale));

    evidence.running = false;
    assert!(matches!(fleet_display(&evidence), FleetDisplay::Unmounted));
    evidence.disk = false;
    assert!(matches!(fleet_display(&evidence), FleetDisplay::NotRunning));
}

#[test]
fn allocated_unmounted_disk_counts_as_incomplete() {
    assert!(fleet_incomplete(FleetSampleStatus::Unmounted, true, true, false));
    assert!(!fleet_incomplete(FleetSampleStatus::Unmounted, true, false, false));
    assert!(!fleet_incomplete(FleetSampleStatus::Unmounted, false, true, false));
    assert!(fleet_incomplete(FleetSampleStatus::Complete, false, false, false));
    assert!(!fleet_incomplete(FleetSampleStatus::NotRunning, false, false, false));
    assert!(fleet_incomplete(FleetSampleStatus::Incomplete, false, false, false));
}

#[test]
fn fleet_uses_the_oldest_timestamp_and_keeps_unaged_values_as_stale() {
    use cma_usage::fleet_summary::Fleet;
    use cma_usage::sandbox_metrics::{
        Aggregate, AllocatedPeriod, Billing, Capacity, Measured, Measurement, Metric, MetricState,
        Owner, Row, FRESHNESS_SECONDS,
    };

    let at = 1_700_200_000;
    let with_sample = |id: &str, observed_at: Option<f64>| {
        let stats = std::array::from_fn(|_| Aggregate {
            covered_seconds: 60.0,
            expected_seconds: 60.0,
            latest: Some(1.0),
            observed_at,
            ..Default::default()
        });
        let [cpu, memory, disk] = [Metric::Cpu, Metric::Memory, Metric::Disk].map(|metric| {
            let mut value = Measurement::project(&stats[metric.index()], metric, at, true, 0.0);
            value.latest = Some(1.0);
            value
        });
        let row = Row {
            sandbox_id: id.into(),
            name: id.into(),
            owner: Owner {
                subject: "synthetic-owner".into(),
                display_name: None,
            },
            status: "active".into(),
            lifecycle: None,
            runtime_version: None,
            agent_count: 1,
            last_activity_at: Some(at),
            allocation: Capacity {
                cpu_cores: 1.0,
                memory_bytes: 1024.0,
                disk_bytes: 1024.0,
            },
            allocated_period: AllocatedPeriod {
                complete: true,
                ..Default::default()
            },
            measured: Measured { cpu, memory, disk },
            billing: Billing::default(),
            shared_sandbox_usage: false,
        };
        (row, stats)
    };

    let oldest = (at - FRESHNESS_SECONDS) as f64;
    let (recent, recent_stats) = with_sample("synthetic-recent", Some(at as f64));
    let (older, older_stats) = with_sample("synthetic-older", Some(oldest));
    let mut fleet = Fleet::default();
    fleet.add(&recent, &recent_stats);
    fleet.add(&older, &older_stats);

    let fresh = fleet.measured(at, true).cpu;
    assert_eq!(fresh.observed_at, Some(oldest));
    assert_eq!(fresh.latest, Some(2.0));

    let older_than_threshold = fleet.measured(at + 1, true).cpu;
    assert_eq!(older_than_threshold.state, MetricState::Stale);
    assert_eq!(older_than_threshold.latest, None);
    assert_eq!(older_than_threshold.last_observed, Some(2.0));

    let (unaged, unaged_stats) = with_sample("synthetic-unaged", None);
    fleet.add(&unaged, &unaged_stats);
    let missing_timestamp = fleet.measured(at, true).cpu;
    assert_eq!(missing_timestamp.state, MetricState::Stale);
    assert_eq!(missing_timestamp.latest, None);
    assert_eq!(missing_timestamp.last_observed, Some(3.0));
}
