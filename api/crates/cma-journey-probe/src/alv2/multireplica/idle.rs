use std::collections::BTreeSet;

pub(super) mod recorded;

use super::metrics::{idle_cpu, Point, Series, Window};
use super::{present, ready_replicas, require, CheckError, Checked, Process, MIN_REPLICAS, SECOND};

const CADENCE_NS: u64 = 15 * SECOND;
const DURATION_NS: u64 = 1800 * SECOND;
const EDGE_NS: u64 = 300 * SECOND;

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MemoryPolicy {
    pub(crate) growth_limit_bps: u64,
    pub(crate) slope_limit_bytes_per_hour: u64,
}

pub(crate) struct Replica<'a> {
    pub(crate) cpu_time: Series<'a>,
    pub(crate) rss_bytes: Series<'a>,
    pub(crate) working_set_bytes: Series<'a>,
    pub(crate) approved_cpu_millicores: u32,
    pub(crate) reconciliation_sweeps_ns: &'a [u64],
}

pub(crate) struct Scan<'a> {
    pub(crate) process: Process<'a>,
    pub(crate) rank: u32,
    pub(crate) inventory_global: bool,
    pub(crate) shard_predicate_verified: bool,
}

pub(crate) struct RenewalTick<'a> {
    pub(crate) process: Process<'a>,
    pub(crate) owned_agents: usize,
    pub(crate) owner_update_many: u32,
    pub(crate) other_owner_commands: u32,
    pub(crate) lifecycle_commands: u32,
    pub(crate) heartbeat_commands: u32,
}

pub(crate) struct Evidence<'a> {
    pub(crate) window: Window,
    pub(crate) metric_duration_ns: u64,
    pub(crate) max_gap_ns: u64,
    pub(crate) ready: &'a [Process<'a>],
    pub(crate) active_resources: &'a [&'a str],
    pub(crate) paused_resources: &'a [&'a str],
    /// User-class traffic count over the complete window, excluding health and metrics.
    pub(crate) user_requests: Option<u64>,
    pub(crate) cpu_basis_approved: bool,
    pub(crate) memory_policy: Option<MemoryPolicy>,
    pub(crate) replicas: &'a [Replica<'a>],
    pub(crate) sweep_resolution_ns: u64,
    pub(crate) scans: &'a [Scan<'a>],
    pub(crate) batch_enabled: bool,
    pub(crate) renewal_override_unset: bool,
    pub(crate) full_owned_cohort: usize,
    pub(crate) renewal_ticks: &'a [RenewalTick<'a>],
}

pub(super) fn validate(evidence: Evidence<'_>) -> Checked<()> {
    validate_with_metrics(&evidence, |replica, policy| {
        let cpu = replica
            .cpu_time
            .counter_delta(evidence.metric_duration_ns, evidence.max_gap_ns)?;
        idle_cpu(
            cpu,
            evidence.window.lower_ns,
            replica.approved_cpu_millicores,
        )?;
        for series in [&replica.rss_bytes, &replica.working_set_bytes] {
            validate_memory(
                series,
                evidence.metric_duration_ns,
                evidence.max_gap_ns,
                policy,
            )?;
        }
        Ok(())
    })
}

pub(super) fn validate_with_metrics(
    evidence: &Evidence<'_>,
    check_metrics: impl Fn(&Replica<'_>, MemoryPolicy) -> Checked<()>,
) -> Checked<()> {
    evidence.window.validate()?;
    ready_replicas(evidence.ready, MIN_REPLICAS)?;
    require(
        evidence.window.lower_ns >= DURATION_NS,
        "idle_window_duration",
    )?;
    require(
        (evidence.window.lower_ns..=evidence.window.upper_ns)
            .contains(&evidence.metric_duration_ns),
        "idle_metric_window_mismatch",
    )?;
    let resources: BTreeSet<_> = evidence
        .active_resources
        .iter()
        .chain(evidence.paused_resources)
        .copied()
        .collect();
    require(
        resources.len() == 100
            && resources.len() == evidence.active_resources.len() + evidence.paused_resources.len()
            && !resources.contains("")
            && !evidence.active_resources.is_empty()
            && !evidence.paused_resources.is_empty(),
        "idle_sandbox_census",
    )?;
    require(
        present(evidence.user_requests, "missing_idle_traffic_census")? == 0,
        "idle_user_traffic",
    )?;
    let policy = present(evidence.memory_policy, "missing_memory_policy_approval")?;
    if !evidence.cpu_basis_approved {
        return Err(CheckError::Blocked("missing_cpu_basis_approval"));
    }
    let mut covered = BTreeSet::new();
    for replica in evidence.replicas {
        let process = replica.cpu_time.process;
        require(
            evidence.ready.contains(&process)
                && covered.insert(process)
                && process == replica.rss_bytes.process
                && process == replica.working_set_bytes.process,
            "idle_replica_metric_identity",
        )?;
        check_metrics(replica, policy)?;
        validate_cadence(
            replica.reconciliation_sweeps_ns,
            evidence.metric_duration_ns,
            evidence.sweep_resolution_ns,
        )?;
    }
    if covered.len() != evidence.ready.len() {
        return Err(CheckError::Blocked("missing_idle_replica_metrics"));
    }
    validate_scans(evidence)?;
    validate_renewal(evidence)
}

pub(crate) fn validate_memory(
    series: &Series<'_>,
    duration_ns: u64,
    max_gap_ns: u64,
    policy: MemoryPolicy,
) -> Checked<()> {
    series.coverage(duration_ns, max_gap_ns)?;
    if duration_ns < 2 * EDGE_NS {
        return Err(CheckError::Blocked("memory_observation_window_too_short"));
    }
    // Each bounded interval uses the gauge value sampled at its start.
    // Both integration spans are five minutes, so their denominators cancel.
    let first = gauge_area(series.points, 0, EDGE_NS)?;
    let last = gauge_area(series.points, duration_ns - EDGE_NS, duration_ns)?;
    if first == 0 {
        return Err(CheckError::Blocked("missing_memory_baseline"));
    }
    if last > first {
        let increase = product(last - first, 10_000)?;
        let allowed = product(first, u128::from(policy.growth_limit_bps))?;
        require(increase <= allowed, "idle_memory_growth")?;
    }
    validate_slope(series.points, policy.slope_limit_bytes_per_hour)
}

pub(super) struct GaugeBounds {
    pub(super) start_lower: i128,
    pub(super) start_upper: i128,
    pub(super) end_lower: i128,
    pub(super) end_upper: i128,
    pub(super) duration: u64,
}

pub(super) fn validate_bracketed_memory(
    points: &[Point],
    always_inside: std::ops::RangeInclusive<usize>,
    bounds: GaugeBounds,
    policy: MemoryPolicy,
) -> Checked<()> {
    if bounds.duration < 2 * EDGE_NS {
        return Err(CheckError::Blocked("memory_observation_window_too_short"));
    }
    let start_lower = u64::try_from(bounds.start_lower.max(0))
        .map_err(|_| CheckError::Failed("memory_bound_range"))?;
    let start_upper = u64::try_from(bounds.start_upper.max(0))
        .map_err(|_| CheckError::Failed("memory_bound_range"))?;
    let horizon = present(points.last(), "missing_memory_baseline")?.time_ns;
    let end_lower = u64::try_from(bounds.end_lower.clamp(0, i128::from(horizon)))
        .map_err(|_| CheckError::Failed("memory_bound_range"))?;
    let end_upper = u64::try_from(bounds.end_upper.clamp(0, i128::from(horizon)))
        .map_err(|_| CheckError::Failed("memory_bound_range"))?;
    let first = gauge_area_bounds(points, start_lower, start_upper)?;
    let last = gauge_area_bounds(
        points,
        end_lower.saturating_sub(EDGE_NS),
        end_upper.saturating_sub(EDGE_NS),
    )?;
    if first.0 == 0 {
        return Err(CheckError::Blocked("missing_memory_baseline"));
    }
    let within = |from: u128, to: u128| -> Checked<bool> {
        Ok(product(to.saturating_sub(from), 10_000)?
            <= product(from, u128::from(policy.growth_limit_bps))?)
    };
    if !within(first.1, last.0)? {
        return Err(CheckError::Failed("idle_memory_growth"));
    }
    if !within(first.0, last.1)? {
        return Err(CheckError::Blocked("uncertain_idle_memory_growth"));
    }
    // An uncertain edge can change which actual samples enter the fit.
    // Every supported membership must satisfy the approved slope.
    let mut failed = 0;
    let mut passed = 0;
    for first in 0..=*always_inside.start() {
        for last in *always_inside.end()..points.len() {
            if first == last {
                return Err(CheckError::Blocked("memory_slope_denominator"));
            }
            let first_at = i128::from(points[first].time_ns);
            let last_at = i128::from(points[last].time_ns);
            if first_at < bounds.start_lower || last_at > bounds.end_upper {
                continue;
            }
            match validate_slope(&points[first..=last], policy.slope_limit_bytes_per_hour) {
                Ok(()) => passed += 1,
                Err(CheckError::Failed("idle_memory_slope")) => failed += 1,
                Err(error) => return Err(error),
            }
        }
    }
    match (passed, failed) {
        (0, 0) => Err(CheckError::Blocked("memory_slope_denominator")),
        (0, _) => Err(CheckError::Failed("idle_memory_slope")),
        (_, 0) => Ok(()),
        _ => Err(CheckError::Blocked("uncertain_idle_memory_slope")),
    }
}

fn gauge_area_bounds(points: &[Point], from: u64, to: u64) -> Checked<(u128, u128)> {
    let last_start = present(points.last(), "missing_memory_baseline")?
        .time_ns
        .checked_sub(EDGE_NS)
        .ok_or(CheckError::Blocked("metric_window_incomplete"))?;
    let from = from.min(last_start);
    let to = to.min(last_start);
    let mut min = gauge_area(points, from, from + EDGE_NS)?;
    let mut max = min;
    for start in std::iter::once(to).chain(
        points
            .iter()
            .flat_map(|point| {
                [Some(point.time_ns), point.time_ns.checked_sub(EDGE_NS)]
                    .into_iter()
                    .flatten()
            })
            .filter(|start| (from..=to).contains(start)),
    ) {
        let area = gauge_area(points, start, start + EDGE_NS)?;
        min = min.min(area);
        max = max.max(area);
    }
    Ok((min, max))
}

fn gauge_area(points: &[Point], from: u64, to: u64) -> Checked<u128> {
    points.windows(2).try_fold(0_u128, |area, pair| {
        let overlap = pair[1]
            .time_ns
            .min(to)
            .saturating_sub(pair[0].time_ns.max(from));
        let slice = u128::from(overlap) * u128::from(pair[0].value);
        present(area.checked_add(slice), "memory_integral_overflow")
    })
}

fn product(left: u128, right: u128) -> Checked<u128> {
    present(left.checked_mul(right), "memory_arithmetic_overflow")
}

fn validate_slope(points: &[Point], max_bytes_per_hour: u64) -> Checked<()> {
    // OLS slope = (n Σxy − Σx Σy)/(n Σx² − (Σx)²). Keep the exact
    // rational in bytes per nanosecond until comparing the hourly bound.
    let (mut x, mut y, mut xx, mut xy) = (0_u128, 0_u128, 0_u128, 0_u128);
    let sum =
        |total: u128, value: u128| present(total.checked_add(value), "memory_arithmetic_overflow");
    for point in points {
        let time = u128::from(point.time_ns);
        let memory = u128::from(point.value);
        x = sum(x, time)?;
        y = sum(y, memory)?;
        xx = sum(xx, product(time, time)?)?;
        xy = sum(xy, product(time, memory)?)?;
    }
    let n = points.len() as u128;
    let denominator = present(
        product(n, xx)?.checked_sub(product(x, x)?),
        "memory_slope_denominator",
    )?;
    if denominator == 0 {
        return Err(CheckError::Blocked("memory_slope_denominator"));
    }
    let numerator = product(n, xy)?.saturating_sub(product(x, y)?);
    let hour_ns = u128::from(3600 * SECOND);
    require(
        product(numerator, hour_ns)? <= product(denominator, u128::from(max_bytes_per_hour))?,
        "idle_memory_slope",
    )
}

fn validate_cadence(sweeps: &[u64], duration_ns: u64, resolution_ns: u64) -> Checked<()> {
    if sweeps.len() < 2 || resolution_ns >= CADENCE_NS {
        return Err(CheckError::Blocked("missing_reconciliation_cadence"));
    }
    let lower = CADENCE_NS - resolution_ns;
    let upper = CADENCE_NS + resolution_ns;
    for times in sweeps.windows(2) {
        let interval = times[1]
            .checked_sub(times[0])
            .ok_or(CheckError::Failed("unordered_sweeps"))?;
        require(
            (lower..=upper).contains(&interval),
            "idle_reconciliation_cadence",
        )?;
    }
    let tail = duration_ns
        .checked_sub(sweeps[sweeps.len() - 1])
        .ok_or(CheckError::Failed("sweep_outside_idle_window"))?;
    if sweeps[0] > upper || tail > upper {
        return Err(CheckError::Blocked("incomplete_idle_sweep_window"));
    }
    Ok(())
}

fn validate_scans(evidence: &Evidence<'_>) -> Checked<()> {
    let mut scoped = BTreeSet::new();
    let mut global = false;
    for scan in evidence.scans {
        require(
            evidence.ready.contains(&scan.process),
            "unknown_idle_scan_process",
        )?;
        if scan.inventory_global {
            require(scan.rank == 0, "global_orphan_scan_by_nonleader")?;
            global = true;
        } else {
            require(scan.shard_predicate_verified, "unsharded_idle_scan")?;
            scoped.insert(scan.process);
        }
    }
    if !global || scoped.len() != evidence.ready.len() {
        return Err(CheckError::Blocked("missing_idle_scan_scope"));
    }
    Ok(())
}

fn validate_renewal(evidence: &Evidence<'_>) -> Checked<()> {
    require(
        evidence.batch_enabled && evidence.renewal_override_unset,
        "default_batch_renewal",
    )?;
    require(
        evidence.full_owned_cohort >= 9,
        "invalid_full_renewal_cohort",
    )?;
    let mut seen = BTreeSet::new();
    let mut command_counts = None;
    for tick in evidence.renewal_ticks {
        require(
            evidence.ready.contains(&tick.process)
                && tick.owned_agents > 0
                && tick.owner_update_many == 1
                && tick.other_owner_commands == 0
                && tick.lifecycle_commands <= 3
                && tick.heartbeat_commands <= 1,
            "invalid_batch_renewal_commands",
        )?;
        // Allow an independently observed tick with fewer lifecycle writes
        // when a collection had no renewable work.
        let counts = (tick.lifecycle_commands, tick.heartbeat_commands);
        if let Some(previous) = command_counts {
            require(
                counts == previous,
                "batch_command_count_changes_with_cohort",
            )?;
        }
        command_counts = Some(counts);
        seen.insert(tick.owned_agents);
    }
    if [1, 8, 9, evidence.full_owned_cohort]
        .iter()
        .any(|count| !seen.contains(count))
    {
        return Err(CheckError::Blocked("missing_renewal_cohort"));
    }
    Ok(())
}
