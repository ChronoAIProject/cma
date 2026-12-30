//! Unsampled totals. Sum hold_us only from metric=hold, never command events.
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
const MAX_GROUPS: usize = 1024;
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
    // formal: core — Aggregate the sampled metadata and route exact nanoseconds through the inclusive bucket rule. | diagnostics::rules::duration_bucket
    pub fn record(
        &mut self,
        mut key: Group,
        outcome_known: bool,
        duration: Duration,
        docs: Option<u64>,
        failed: bool,
    ) -> Option<Completed> {
        let metric = key.metric;
        if self.groups.len() >= MAX_GROUPS && !self.groups.contains_key(&key) {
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
        value.count = value.count.saturating_add(1);
        value.total_us = value.total_us.saturating_add(micros(duration));
        value.max_us = value.max_us.max(micros(duration));
        // Compare Duration directly: truncating 25 ms + 1 ns to microseconds
        // would incorrectly count an observation above the acceptance boundary.
        let bucket = rules::duration_bucket(duration.as_nanos());
        value.duration_buckets[bucket] = value.duration_buckets[bucket].saturating_add(1);
        value.docs = value.docs.saturating_add(docs.unwrap_or(0));
        value.docs_known = value.docs_known.saturating_add(u64::from(docs.is_some()));
        value.outcomes_unknown = value
            .outcomes_unknown
            .saturating_add(u64::from(metric == "command" && !outcome_known));
        value.failures = value.failures.saturating_add(u64::from(failed));
        let elapsed = self.start.elapsed();
        (elapsed >= Duration::from_secs(10)).then(|| self.drain())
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

// formal: blocked — Convert the platform duration to saturated whole microseconds. | migration_contract::diagnostics_preserve_the_inclusive_time_edges
fn micros(duration: Duration) -> u64 {
    duration.as_micros().min(u128::from(u64::MAX)) as u64
}

pub(crate) mod rules;
pub use rules::{follow_window_contains, DURATION_BOUNDS_US};

#[cfg(test)]
mod tests {
    use super::*;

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
