//! Unsampled totals. Sum hold_us only from metric=hold, never command events.
use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::time::{self, Instant as TokioInstant};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[derive(Hash, PartialEq, Eq)]
pub struct Group {
    pub pool: &'static str,
    pub route: Arc<str>,
    pub worker: &'static str,
    pub phase: &'static str,
    pub command: &'static str,
    pub collection: &'static str,
    pub metric: &'static str,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default)]
pub struct Totals {
    pub count: u64,
    pub total_us: u64,
    pub max_us: u64,
    pub docs: u64,
    pub failures: u64,
    pub docs_known: u64,
    pub outcomes_unknown: u64,
    pub duration_buckets: [u64; DURATION_BOUNDS_US.len() + 1],
}
/// Whole-microsecond aggregates for one pool event class.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct PoolLatencySample {
    pub count: u64,
    pub failures: u64,
    pub total_us: u64,
    pub max_us: u64,
    pub buckets: [u64; 7],
}

pub struct Summary {
    start: Instant,
    groups: HashMap<Group, Totals>,
    pub untracked: u64,
}
impl Default for Summary {
    // formal: blocked — Initialize the accumulator using the monotonic clock and an empty group map. | migration_contract::diagnostics_preserve_the_inclusive_time_edges
    fn default() -> Self {
        Self {
            start: Instant::now(),
            groups: HashMap::new(),
            untracked: 0,
        }
    }
}
pub struct Completed {
    window: Summary,
    elapsed: Duration,
}
impl Summary {
    // formal: blocked — Read the elapsed window and replace the accumulator through its default constructor. | migration_contract::diagnostics_preserve_the_inclusive_time_edges
    pub fn drain(&mut self) -> Completed {
        let elapsed = self.start.elapsed();
        Completed {
            window: std::mem::take(self),
            elapsed,
        }
    }
    // formal: blocked — Select the retained map entry, aggregate one observation, and drain on the monotonic clock boundary. | diagnostic_totals::diagnostic_totals_keep_existing_groups_and_saturate
    pub fn record(
        &mut self,
        mut key: Group,
        outcome_known: bool,
        duration: Duration,
        docs: Option<u64>,
        failed: bool,
    ) -> Option<Completed> {
        let metric = key.metric;
        if rules::group_limit_reached(self.groups.len()) && !self.groups.contains_key(&key) {
            key = Group {
                pool: key.pool,
                route: "overflow".into(),
                worker: "overflow",
                phase: "overflow",
                command: "overflow",
                collection: "overflow",
                metric,
            };
        }
        let value = self.groups.entry(key).or_default();
        rules::record_sample(
            value,
            rules::bounded_micros(duration.as_micros()),
            docs,
            failed,
            metric == "command",
            outcome_known,
        );
        // Use exact nanoseconds for the inclusive bucket threshold.
        let bucket = rules::duration_bucket(duration.as_nanos());
        value.duration_buckets[bucket] = value.duration_buckets[bucket].saturating_add(1);
        rules::window_ready(self.start.elapsed().as_nanos()).then(|| self.drain())
    }
}
pub struct Row {
    pub key: Group,
    pub value: Totals,
    pub elapsed: Duration,
    pub untracked: u64,
}

impl Completed {
    // formal: blocked — Project each retained group and its totals through the map iterator. | migration_contract::diagnostics_preserve_the_inclusive_time_edges
    pub fn into_rows(self) -> impl Iterator<Item = Row> {
        let untracked = self.window.untracked;
        let elapsed = self.elapsed;
        self.window.groups.into_iter().map(move |(key, value)| Row {
            key,
            value,
            elapsed,
            untracked,
        })
    }
}

pub(crate) mod rules;
mod writer;
pub use rules::{
    checkout_admission, command_label, connection_id, connection_port, diagnostic_detail,
    diagnostic_retention, diagnostic_sample_ordinal, exception_label, follow_window_contains,
    next_wake_delay_ns, pool_latency_bucket, record_pool_latency, DURATION_BOUNDS_US,
};
mod periodic;
#[cfg(verus_keep_ghost)]
pub use periodic::periodic_flush_seconds;
pub use periodic::start_periodic_diagnostics;
pub use writer::DiagnosticWriter;

/// Observe each wake of a one-second monotonic timer. Missed wakes are skipped and the phase is preserved.
// formal: blocked — Read and await Tokio's monotonic clock, then deliver its measured wake and lag. | diagnostic_totals::wake_timer_preserves_phase_and_skips_missed_wakes
pub async fn sample_wake_lag(mut observe: impl FnMut(TokioInstant, Duration)) {
    let interval = Duration::from_nanos(u64::from(rules::WAKE_INTERVAL_NS));
    let mut scheduled = TokioInstant::now() + interval;
    loop {
        time::sleep_until(scheduled).await;
        let now = TokioInstant::now();
        let lag = now.saturating_duration_since(scheduled);
        observe(now, lag);
        scheduled = now + Duration::from_nanos(u64::from(next_wake_delay_ns(lag.as_nanos())));
    }
}

/// Pair an ephemeral driver connection ID with the server address of its pool.
/// For command spans use a TCP host and port pair or a Unix socket path.
// formal: blocked — The address and ID use the standard library's Hash implementation. | diagnostic_totals::connection_pairing_preserves_driver_addresses_and_numeric_bounds
pub fn connection_key<A: Hash + ?Sized>(address: &A, id: u32) -> u64 {
    let mut hash = DefaultHasher::new();
    (address, id).hash(&mut hash);
    hash.finish()
}

#[cfg(test)]
mod tests {
    use super::{rules::MAX_GROUPS, *};

    fn group(metric: &'static str) -> Group {
        Group {
            pool: "test",
            route: "route".into(),
            worker: "worker",
            phase: "phase",
            command: "find",
            collection: "fixture",
            metric,
        }
    }
    #[test]
    fn all_fast_work_is_counted_in_the_same_group() {
        let mut summary = Summary::default();
        for _ in 0..1000 {
            assert!(summary
                .record(group("hold"), true, Duration::from_micros(10), None, false)
                .is_none());
        }
        assert_eq!(summary.groups.len(), 1);
        let value = summary.groups.values().next().unwrap();
        assert_eq!(
            (value.count, value.total_us, value.max_us),
            (1000, 10_000, 10)
        );
        summary.start = Instant::now() - Duration::from_secs(11);
        let completed = summary
            .record(group("hold"), true, Duration::from_micros(20), None, true)
            .unwrap();
        assert!(summary.groups.is_empty());
        let value = completed.window.groups.values().next().unwrap();
        assert_eq!(
            (value.count, value.total_us, value.failures),
            (1001, 10_020, 1)
        );
    }
    #[test]
    fn group_overflow_is_bounded_without_losing_duration_totals() {
        let mut summary = Summary::default();
        for i in 0..5000 {
            let mut sample = group("hold");
            sample.route = format!("route-{i}").into();
            summary.record(sample, true, Duration::from_micros(1), None, false);
        }
        assert_eq!(summary.groups.len(), MAX_GROUPS + 1);
        assert_eq!(
            summary.groups.values().map(|v| v.total_us).sum::<u64>(),
            5000
        );
        assert_eq!(
            summary
                .groups
                .iter()
                .find(|(k, _)| k.route.as_ref() == "overflow")
                .unwrap()
                .1
                .count,
            5000 - MAX_GROUPS as u64
        );
    }
    #[test]
    fn duration_buckets_are_inclusive_unsampled_and_do_not_round_down() {
        for metric in ["command", "checkout", "hold"] {
            let mut summary = Summary::default();
            let mut expected = [0u64; DURATION_BOUNDS_US.len() + 1];
            summary.record(group(metric), true, Duration::ZERO, None, false);
            expected[0] += 1;
            for (index, bound) in DURATION_BOUNDS_US.iter().enumerate() {
                let duration = Duration::from_micros(*bound);
                for (sample, bucket) in [
                    (duration - Duration::from_nanos(1), index),
                    (duration, index),
                    (duration + Duration::from_nanos(1), index + 1),
                ] {
                    summary.record(group(metric), true, sample, None, true);
                    expected[bucket] += 1;
                }
            }
            let totals = summary.groups.values().next().unwrap();
            assert_eq!(totals.duration_buckets, expected);
            assert_eq!(totals.duration_buckets.iter().sum::<u64>(), totals.count);
            assert_eq!(totals.failures, 30);
            let completed = summary.drain();
            assert!(summary.groups.is_empty());
            assert_eq!(
                completed
                    .window
                    .groups
                    .values()
                    .next()
                    .unwrap()
                    .duration_buckets,
                expected
            );
        }
    }

    #[test]
    fn duration_buckets_survive_overflow_and_saturate_without_wrapping() {
        let mut summary = Summary::default();
        for index in 0..MAX_GROUPS + 10 {
            let mut sample = group("command");
            sample.route = format!("route-{index}").into();
            summary.record(sample, true, Duration::from_millis(25), None, false);
        }
        let completed = summary.drain();
        assert_eq!(completed.window.groups.len(), MAX_GROUPS + 1);
        assert_eq!(
            completed
                .window
                .groups
                .values()
                .map(|v| v.duration_buckets[3])
                .sum::<u64>(),
            (MAX_GROUPS + 10) as u64
        );
        summary.record(
            group("command"),
            true,
            Duration::from_millis(25),
            None,
            false,
        );
        let totals = summary.groups.values_mut().next().unwrap();
        totals.count = u64::MAX;
        totals.duration_buckets[3] = u64::MAX;
        summary.record(
            group("command"),
            true,
            Duration::from_millis(25),
            None,
            false,
        );
        let totals = summary.groups.values().next().unwrap();
        assert_eq!(totals.count, u64::MAX);
        assert_eq!(totals.duration_buckets[3], u64::MAX);
    }
}
