use super::*;
use crate::{
    sandbox_metrics::projection::{add_summary, row as projected_row, Accumulator},
    store::{sandbox_metric_rollups::LiveReading, usage_reports::inventory::Inventory},
};
use layer2_core::{
    sandbox_usage::{Allocation, SandboxUsage, UsageTotals},
    SandboxId, SubjectId,
};
use MetricState::{NotRunning, Ok, Partial, Stale, Unavailable, Unmounted};

const AS_OF: u64 = 1_700_200_000;
const WINDOW_FROM: u64 = AS_OF - 86_400;
const CUTOFF: u64 = AS_OF - FINALIZATION_DELAY_SECONDS;
const GIB: f64 = 1_073_741_824.0;

fn report_fixture() -> Report {
    let query = ReportInput {
        from: Some(WINDOW_FROM),
        to: Some(CUTOFF),
        step_seconds: Some(60),
        ..Default::default()
    }
    .validate(AS_OF)
    .unwrap();
    Report {
        schema_version: 1,
        report_id: "umr_00000000000000000000000000000001".into(),
        status: ReportStatus::Ready,
        report_complete: true,
        scope: Scope {
            principal: "operator".into(),
            admin: true,
        },
        query,
        as_of: AS_OF,
        measurement_cutoff: CUTOFF,
        effective_range: Range {
            from: WINDOW_FROM,
            to: CUTOFF,
        },
        expires_at: AS_OF + REPORT_TTL_SECONDS,
        allocation_watermark: "fixture".into(),
        mapping_revision: 1,
        available_from: None,
        tracking_started_at: Some(WINDOW_FROM),
        warnings: Vec::new(),
        source_health: "ok".into(),
        summary: None,
        poll_url: "/api/v1/admin/usage/metrics/reports/umr_00000000000000000000000000000001".into(),
        retry_after_seconds: 0,
    }
}

fn inventory(id: &str, owner: &str, running: bool, disk_gib: u32) -> Inventory {
    Inventory {
        state: SandboxUsage {
            sandbox_id: SandboxId(id.into()),
            owner: SubjectId(owner.into()),
            name: id.into(),
            status: if running { "active" } else { "paused" }.into(),
            allocation: Allocation {
                running,
                cpu_millis: if running { 2000 } else { 0 },
                memory_mib: if running { 4096 } else { 0 },
                disk_gib,
            },
            created_at: WINDOW_FROM - 200_000,
            tracking_started_at: WINDOW_FROM - 200_000,
            last_observed_at: AS_OF,
            source_seq: 1,
            source_revision: 1,
            revision: 1,
            has_started: true,
            complete_lifecycle: true,
            totals: UsageTotals::default(),
        },
        sandbox: None,
        sandbox_quarantined: false,
        agent_count: 1,
    }
}

fn covered(values: [f64; 3], observed_at: f64, avail: Option<f64>) -> [Aggregate; 3] {
    values.map(|value| Aggregate {
        integral: value * 60.0,
        display_integral: value * 60.0,
        covered_seconds: 60.0,
        expected_seconds: 60.0,
        min: Some(value),
        max: Some(value),
        observed_at: Some(observed_at),
        latest: Some(value),
        latest_capacity: Some(10.0 * GIB),
        available_from: avail,
        ..Default::default()
    })
}

fn live(owner: &str, at: f64, vals: [f64; 3], disk_capacity: f64) -> LiveReading {
    LiveReading {
        owner: owner.into(),
        observed_at: at as u64,
        metrics: [0, 1, 2].map(|i| Aggregate {
            observed_at: Some(at),
            latest: Some(vals[i]),
            latest_capacity: (i == 2).then_some(disk_capacity),
            ..Default::default()
        }),
    }
}

fn acc_with(metrics: [Aggregate; 3], expected: f64) -> Accumulator {
    let mut accumulator = Accumulator::default();
    accumulator.allocation.uptime_seconds = expected;
    accumulator.allocation.disk_retained_seconds = expected;
    accumulator.metrics = metrics;
    accumulator
}

fn row(id: &str, running: bool, metrics: [Aggregate; 3], at: u64) -> (Row, [Aggregate; 3]) {
    let item = Row {
        sandbox_id: id.into(),
        name: id.into(),
        owner: Owner {
            subject: "owner-1".into(),
            display_name: None,
        },
        status: if running { "active" } else { "paused" }.into(),
        lifecycle: None,
        runtime_version: None,
        agent_count: 1,
        last_activity_at: Some(at),
        allocation: Capacity {
            cpu_cores: if running { 2.0 } else { 0.0 },
            memory_bytes: if running { 4.0 * GIB } else { 0.0 },
            disk_bytes: 10.0 * GIB,
        },
        allocated_period: AllocatedPeriod {
            complete: true,
            ..Default::default()
        },
        measured: Measured {
            cpu: Measurement::project(&metrics[0], Metric::Cpu, at, running, 0.0),
            memory: Measurement::project(&metrics[1], Metric::Memory, at, running, 0.0),
            disk: Measurement::project(&metrics[2], Metric::Disk, at, running, 0.0),
        },
        billing: Billing::default(),
        shared_sandbox_usage: false,
    };
    (item, metrics)
}

fn fleet_of(rows: &[&(Row, [Aggregate; 3])], at: u64, running: bool) -> Measured {
    let mut fleet = Fleet::default();
    for (r, stats) in rows {
        fleet.add(r, stats);
    }
    fleet.measured(at, running)
}

fn approx(actual: Option<f64>, expected: Option<f64>) {
    match (actual, expected) {
        (Some(a), Some(e)) => assert!((a - e).abs() < 1e-9, "expected {e}, got {a}"),
        _ => assert_eq!(actual, expected),
    }
}

fn check(
    m: &Measurement,
    state: MetricState,
    latest: Option<f64>,
    last: Option<f64>,
    at: Option<f64>,
) {
    assert_eq!(m.state, state);
    approx(m.latest, latest);
    approx(m.last_observed, last);
    assert_eq!(m.observed_at, at);
}

#[test]
fn fresh_and_stale_rows_keep_fresh_observed_at_and_partial_state() {
    let report = report_fixture();
    let fresh_a = (AS_OF - 15) as f64;
    let fresh_b = (AS_OF - 45) as f64;
    let stale_ts = (WINDOW_FROM - 172_800) as f64;
    let rollup_ts = (CUTOFF - 30) as f64;

    for stale_has_full_window_coverage in [false, true] {
        let mut summary = Summary::default();
        let mut fleet = Fleet::default();

        for (id, owner, disk, avail, live_at, vals) in [
            (
                "sbx_a",
                "owner-1",
                10,
                WINDOW_FROM,
                fresh_a,
                [0.019, 0.5 * GIB, 0.2 * GIB],
            ),
            (
                "sbx_b",
                "owner-2",
                20,
                WINDOW_FROM + 60,
                fresh_b,
                [0.011, 0.288 * GIB, 0.133 * GIB],
            ),
        ] {
            let acc = acc_with(covered(vals, rollup_ts, Some(avail as f64)), 60.0);
            let lr = live(owner, live_at, vals, f64::from(disk) * GIB);
            let r = projected_row(&acc, &inventory(id, owner, true, disk), Some(&lr), &report);
            add_summary(&mut summary, &r, &mut fleet, &acc);
        }

        let stale_vals = [0.5, 2.0 * GIB, 1.0 * GIB];
        let stale_acc = if stale_has_full_window_coverage {
            // Covered during the finalized window, then stopped reporting live.
            acc_with(
                covered(stale_vals, rollup_ts, Some(WINDOW_FROM as f64)),
                60.0,
            )
        } else {
            // No samples in the 24h window; only a 2-day-old retained live reading.
            acc_with(Default::default(), 60.0)
        };
        let stale_live = live("owner-3", stale_ts, stale_vals, 50.0 * GIB);
        let stale_row = projected_row(
            &stale_acc,
            &inventory("sbx_stale", "owner-3", true, 50),
            Some(&stale_live),
            &report,
        );
        assert_eq!(
            (stale_row.measured.cpu.state, stale_row.measured.cpu.latest),
            (Stale, None)
        );
        if !stale_has_full_window_coverage {
            assert_eq!(stale_row.measured.cpu.observed_at, Some(stale_ts));
        }
        add_summary(&mut summary, &stale_row, &mut fleet, &stale_acc);

        let avail = fleet
            .totals
            .iter()
            .filter_map(|a| a.available_from.map(|v| v as u64))
            .min()
            .unwrap();
        assert_eq!(avail, WINDOW_FROM);

        let m = fleet.measured(AS_OF, summary.running_count > 0);
        for (reading, expected) in [
            (&m.cpu, 0.019 + 0.011),
            (&m.memory, (0.5 + 0.288) * GIB),
            (&m.disk, (0.2 + 0.133) * GIB),
        ] {
            check(
                reading,
                Partial,
                Some(expected),
                Some(expected),
                Some(fresh_b),
            );
            assert!(reading.observed_at.unwrap() >= avail as f64);
        }
        assert_eq!(m.disk.filesystem_capacity_bytes, Some(30.0 * GIB));
    }
}

#[test]
fn fresh_and_paused_rows_ignore_paused_stale_timestamp() {
    let report = report_fixture();
    let fresh = (AS_OF - 20) as f64;
    let paused = (WINDOW_FROM - 172_800) as f64;
    let mut summary = Summary::default();
    let mut fleet = Fleet::default();

    let vals = [0.4, GIB, 0.5 * GIB];
    let acc = acc_with(
        covered(vals, (CUTOFF - 30) as f64, Some(WINDOW_FROM as f64)),
        60.0,
    );
    let lr = live("owner-1", fresh, vals, 10.0 * GIB);
    let r = projected_row(
        &acc,
        &inventory("sbx_active", "owner-1", true, 10),
        Some(&lr),
        &report,
    );
    add_summary(&mut summary, &r, &mut fleet, &acc);

    let p_acc = acc_with(Default::default(), 0.0);
    let p_lr = live("owner-2", paused, [2.0, 3.0 * GIB, 4.0 * GIB], 20.0 * GIB);
    let p_row = projected_row(
        &p_acc,
        &inventory("sbx_paused", "owner-2", false, 20),
        Some(&p_lr),
        &report,
    );
    assert_eq!(
        (p_row.measured.cpu.state, p_row.measured.disk.state),
        (NotRunning, Unmounted)
    );
    add_summary(&mut summary, &p_row, &mut fleet, &p_acc);

    let m = fleet.measured(AS_OF, summary.running_count > 0);
    check(&m.cpu, Ok, Some(0.4), Some(0.4), Some(fresh));
    check(&m.memory, Ok, Some(GIB), Some(GIB), Some(fresh));
    // Paused sandbox still retains an unmounted home PVC.
    check(
        &m.disk,
        Partial,
        Some(0.5 * GIB),
        Some(0.5 * GIB),
        Some(fresh),
    );
    assert_eq!(m.disk.filesystem_capacity_bytes, Some(10.0 * GIB));
}

#[test]
fn all_stale_rows_return_stale_with_null_latest_and_retained_last_observed() {
    let report = report_fixture();
    let older = (WINDOW_FROM - 172_800) as f64;
    let newer = (AS_OF - 600) as f64;
    let mut summary = Summary::default();
    let mut fleet = Fleet::default();

    // No rollup samples in the window; both rows only carry old retained live readings.
    for (id, owner, ts, vals) in [
        ("sbx_stale_1", "owner-1", older, [0.25, GIB, 2.0 * GIB]),
        (
            "sbx_stale_2",
            "owner-2",
            newer,
            [0.75, 2.0 * GIB, 3.0 * GIB],
        ),
    ] {
        let acc = acc_with(Default::default(), 60.0);
        let lr = live(owner, ts, vals, 10.0 * GIB);
        let r = projected_row(&acc, &inventory(id, owner, true, 10), Some(&lr), &report);
        assert_eq!(r.measured.cpu.state, Stale);
        add_summary(&mut summary, &r, &mut fleet, &acc);
    }

    let m = fleet.measured(AS_OF, summary.running_count > 0);
    for (reading, retained) in [(&m.cpu, 1.0), (&m.memory, 3.0 * GIB), (&m.disk, 5.0 * GIB)] {
        check(reading, Stale, None, Some(retained), Some(older));
    }
    assert_eq!(m.disk.filesystem_capacity_bytes, None);
}

#[test]
fn contributor_outside_freshness_window_degrades_aggregate_to_stale() {
    let at = 1_700_000_000_u64;
    let ts = at as f64;
    let r1 = row(
        "sbx_1",
        true,
        covered([1.5, 2.0 * GIB, 3.0 * GIB], ts, None),
        at,
    );

    // At the exact 90-second freshness boundary, latest stays fresh.
    let boundary = fleet_of(&[&r1], at + FRESHNESS_SECONDS, true);
    check(&boundary.cpu, Ok, Some(1.5), Some(1.5), Some(ts));
    assert_eq!(boundary.disk.filesystem_capacity_bytes, Some(10.0 * GIB));

    // One second past the 90-second threshold, latest drops to None and state becomes Stale.
    let later = at + FRESHNESS_SECONDS + 1;
    let expired = fleet_of(&[&r1], later, true);
    for (reading, retained) in [
        (&expired.cpu, 1.5),
        (&expired.memory, 2.0 * GIB),
        (&expired.disk, 3.0 * GIB),
    ] {
        check(reading, Stale, None, Some(retained), Some(ts));
    }
    assert_eq!(expired.disk.filesystem_capacity_bytes, None);

    // Combining a fresh contributor with an expired latest contributor stays Stale.
    let r2 = row(
        "sbx_2",
        true,
        covered([0.5, GIB, GIB], (later - 10) as f64, None),
        later,
    );
    let mixed = fleet_of(&[&r1, &r2], later, true);
    check(&mixed.cpu, Stale, None, Some(2.0), Some(ts));

    // A latest contributor missing observed_at cannot masquerade as fresh.
    let mut no_ts = row("sbx_no_ts", true, covered([0.5, GIB, GIB], ts, None), at);
    no_ts.0.measured.cpu.observed_at = None;
    let missing_ts = fleet_of(&[&no_ts], at, true);
    check(&missing_ts.cpu, Stale, None, Some(0.5), None);
}

#[test]
fn mixed_fresh_missing_and_not_running_rows_preserve_existing_states() {
    let at = AS_OF;
    let fresh = (at - 20) as f64;
    let stale = (at - 3_600) as f64;
    let r_a = row(
        "sbx_a",
        true,
        covered([1.0, GIB, 2.0 * GIB], fresh, None),
        at,
    );
    let r_b = row(
        "sbx_b",
        true,
        covered([2.0, 2.0 * GIB, 3.0 * GIB], fresh, None),
        at,
    );
    let missing = row("sbx_missing", true, Default::default(), at);
    let r_stale = row(
        "sbx_stale",
        true,
        covered([0.5, GIB, 4.0 * GIB], stale, None),
        at,
    );
    let stopped = row(
        "sbx_stopped",
        false,
        covered([0.5, GIB, 4.0 * GIB], stale, None),
        at,
    );

    // 1. All-fresh rows with full coverage stay Ok.
    let ok = fleet_of(&[&r_a, &r_b], at, true);
    check(&ok.cpu, Ok, Some(3.0), Some(3.0), Some(fresh));
    assert_eq!(
        (ok.disk.state, ok.disk.filesystem_capacity_bytes),
        (Ok, Some(20.0 * GIB))
    );

    // 2. Fresh + Unavailable stays Partial with fresh latest and fresh observed_at.
    assert_eq!(missing.0.measured.cpu.state, Unavailable);
    let partial = fleet_of(&[&r_a, &missing], at, true);
    check(&partial.cpu, Partial, Some(1.0), Some(1.0), Some(fresh));

    // 3. Stale + Unavailable stays Stale with retained last_observed and stale observed_at.
    let stale_missing = fleet_of(&[&r_stale, &missing], at, true);
    check(&stale_missing.cpu, Stale, None, Some(0.5), Some(stale));

    // 4. All-Unavailable rows stay Unavailable with null latest/last_observed/observed_at.
    let unavail = fleet_of(&[&missing], at, true);
    for reading in [&unavail.cpu, &unavail.memory, &unavail.disk] {
        check(reading, Unavailable, None, None, None);
    }

    // 5. All not-running rows keep NotRunning / Unmounted and retain last_observed.
    let off = fleet_of(&[&stopped], at, false);
    check(&off.cpu, NotRunning, None, Some(0.5), Some(stale));
    check(&off.memory, NotRunning, None, Some(GIB), Some(stale));
    check(&off.disk, Unmounted, None, Some(4.0 * GIB), Some(stale));
}
