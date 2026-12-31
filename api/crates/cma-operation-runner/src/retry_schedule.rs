//! Bounded advisory retry timing. Entries never confer durable authority.
use crate::agent_ownership::remaining_ns;
use crate::ownership::{lease_span_exceeds_minimum, lease_span_is_live};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_schedule_spec.rs");

// Rule — The next advisory attempt counts exactly one more failure up to the counter limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_failure_count_result(previous, result)))]
pub fn retry_failure_count(previous: u32) -> u32 {
    previous.saturating_add(1)
}

// Rule — Start at one, then double per further failure up to the highest factor representable by the retry counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_backoff_factor_result(failures, result)))]
pub fn retry_backoff_factor(failures: u32) -> u32 {
    let exponent = if failures > 32 {
        31
    } else {
        failures.saturating_sub(1)
    };
    let factor = 1_u32 << exponent;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(factor > 0
            && factor & ((factor - 1) as u32) == 0
            && factor >> exponent == 1) by (bit_vector)
            requires exponent < 32, factor == (1_u32 << exponent);
    }
    factor
}

// Rule — Scale the initial delay by the backoff factor, never exceeding the configured maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_base_delay_result(initial_ns, maximum_ns, factor, result)))]
pub fn retry_base_delay_ns(initial_ns: u128, maximum_ns: u128, factor: u32) -> u128 {
    let scaled = initial_ns.saturating_mul(u128::from(factor));
    if scaled < maximum_ns {
        scaled
    } else {
        maximum_ns
    }
}

// Rule — Inserting an untracked key needs eviction only when the enabled schedule is full.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_eviction_needed_result(existing, count, capacity, result)))]
pub fn retry_eviction_needed(existing: bool, count: usize, capacity: usize) -> bool {
    !existing && capacity > 0 && count >= capacity
}

// Rule — A schedule with zero capacity records no failure or jitter draw.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_has_capacity_result(capacity, result)))]
pub fn retry_has_capacity(capacity: usize) -> bool {
    capacity > 0
}

// Rule — Evict the earliest observation, using the first entry in map order to break ties.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_oldest_entry_result(observations, result)))]
pub fn retry_oldest_entry(observations: &[i128]) -> Option<usize> {
    if observations.is_empty() {
        return None;
    }
    let mut oldest = 0;
    let mut next = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        oldest < next <= observations.len(),
        forall |i: int| 0 <= i < next ==> observations@[oldest as int] <= #[trigger] observations@[i],
        forall |i: int| 0 <= i < oldest ==> observations@[oldest as int] < #[trigger] observations@[i],
        decreases observations.len() - next,
    ))]
    while next < observations.len() {
        if observations[next] < observations[oldest] {
            oldest = next;
        }
        next += 1;
    }
    Some(oldest)
}

// Rule — Random jitter may add at most a tenth of the base delay and at most one second.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_jitter_budget_result(base_ns, result)))]
pub fn retry_jitter_budget_ns(base_ns: u128) -> u128 {
    let tenth = base_ns / 10;
    if tenth < 1_000_000_000 {
        tenth
    } else {
        1_000_000_000
    }
}

// Rule — Add the allowed part of the sampled jitter and cap the full delay at the configured maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_jittered_delay_result(base_ns, maximum_ns, draw_ns, result)))]
pub fn retry_jittered_delay_ns(base_ns: u128, maximum_ns: u128, draw_ns: u128) -> u128 {
    let allowance = retry_jitter_budget_ns(base_ns);
    let extra = if draw_ns <= allowance {
        draw_ns
    } else {
        allowance
    };
    let total = base_ns.saturating_add(extra);
    if total < maximum_ns {
        total
    } else {
        maximum_ns
    }
}

// Rule — Split nanoseconds into whole seconds and a fractional remainder. A representable Duration loses no seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_duration_parts_result(nanos, result)))]
pub fn retry_duration_parts(nanos: u128) -> (u64, u32) {
    let whole = nanos / 1_000_000_000;
    let fraction = nanos % 1_000_000_000;
    let seconds = whole as u64;
    let subsecond = fraction as u32;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((seconds as u128) == whole % (1u128 << 64)) by (bit_vector)
            requires seconds == whole as u64;
        assert(whole <= u64::MAX as u128 ==> whole % (1u128 << 64) == whole) by (bit_vector);
    }
    (seconds, subsecond)
}

// formal: blocked — Construct the standard Duration from the exact components supplied by retry_duration_parts. | retry_schedule::bounded_duration_preserves_seconds_and_fraction
fn from_bounded_ns(nanos: u128) -> Duration {
    let (seconds, nanoseconds) = retry_duration_parts(nanos);
    Duration::new(seconds, nanoseconds)
}

// Rule — Use the low 64 bits of the UUID draw to choose a millisecond in the inclusive jitter budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires maximum_ms <= 1_000, ensures retry_jitter_millis_result(draw, maximum_ms, result)))]
pub fn retry_jitter_millis(draw: u128, maximum_ms: u128) -> u64 {
    let random = draw as u64;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((random as u128) == draw % (1u128 << 64)) by (bit_vector)
            requires random == draw as u64;
    }
    random % (maximum_ms as u64 + 1)
}

pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

pub trait Jitter: Send + Sync {
    fn extra(&self, maximum: Duration) -> Duration;
}

pub struct MonotonicClock;
impl Clock for MonotonicClock {
    // formal: blocked — Sample Tokio's clock at the existing call site. | production_jitter_never_exceeds_its_supplied_budget
    fn now(&self) -> Instant {
        Instant::now()
    }
}

pub struct RandomJitter;
impl Jitter for RandomJitter {
    // formal: blocked — Draw the UUID and convert the caller's bounded duration with retry_jitter_millis. | retry_schedule::jitter_draw_uses_low_bits_and_inclusive_budget
    fn extra(&self, maximum: Duration) -> Duration {
        Duration::from_millis(retry_jitter_millis(uuid::Uuid::new_v4().as_u128(), maximum.as_millis()))
    }
}

pub struct RetryPolicy {
    pub initial: Duration,
    pub maximum: Duration,
    pub retention: Duration,
}

struct Entry {
    failures: u32,
    next: Instant,
    observed: Instant,
}

pub struct RetrySchedule<K> {
    capacity: usize,
    entries: BTreeMap<K, Entry>,
    policy: RetryPolicy,
    clock: Arc<dyn Clock>,
    jitter: Arc<dyn Jitter>,
}

impl<K: Ord + Clone> RetrySchedule<K> {
    // formal: no decision — Initialize the empty retry map and retain its supplied policy and ports.
    pub fn new(
        capacity: usize,
        policy: RetryPolicy,
        clock: Arc<dyn Clock>,
        jitter: Arc<dyn Jitter>,
    ) -> Self {
        Self {
            capacity,
            entries: BTreeMap::new(),
            policy,
            clock,
            jitter,
        }
    }

    // formal: blocked — Read one time and retain map entries through the runner's strict span comparison. | recovery_expiry_eviction_and_restart_only_remove_advisory_history
    pub fn prune(&mut self) {
        let now = self.clock.now();
        self.entries.retain(|_, entry| {
            let elapsed_ns = now.saturating_duration_since(entry.observed).as_nanos();
            lease_span_exceeds_minimum(self.policy.retention.as_nanos(), elapsed_ns)
        });
    }

    // formal: blocked — Prune the map and measure the retained deadline with Tokio if present. | exponential_delays_and_jitter_are_bounded_even_for_hostile_policy_output
    pub fn remaining(&mut self, key: &K) -> Duration {
        self.prune();
        self.entries.get(key).map_or(Duration::ZERO, |entry| {
            entry.next.saturating_duration_since(self.clock.now())
        })
    }

    // formal: blocked — Prune and sample the clock before iterating the deferred keys. | recovery_expiry_eviction_and_restart_only_remove_advisory_history
    pub fn deferred_keys(&mut self) -> impl Iterator<Item = &K> {
        self.prune();
        let now = self.clock.now();
        self.entries.iter().filter_map(move |(key, entry)| {
            lease_span_is_live(remaining_ns(entry.next, now)).then_some(key)
        })
    }

    /// Inspect the retained set after admission/failure has pruned it once.
    // formal: blocked — Read the current BTreeMap membership. | recovery_expiry_eviction_and_restart_only_remove_advisory_history
    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    // formal: blocked — Remove the key's advisory history from the BTreeMap. | recovery_expiry_eviction_and_restart_only_remove_advisory_history
    pub fn recovered(&mut self, key: &K) {
        self.entries.remove(key);
    }

    // formal: blocked — Apply retry_has_capacity, the existing delay rules and retry_oldest_entry before updating the ordered map and sampling the clock. | retry_schedule::eviction_uses_first_earliest_observation
    pub fn failed(&mut self, key: K) -> (u32, Duration) {
        self.prune();
        if !retry_has_capacity(self.capacity) {
            return (0, Duration::ZERO);
        }
        let previous = self.entries.get(&key).map_or(0, |entry| entry.failures);
        let failures = retry_failure_count(previous);
        let multiplier = retry_backoff_factor(failures);
        let maximum_ns = self.policy.maximum.as_nanos();
        let base_ns = retry_base_delay_ns(self.policy.initial.as_nanos(), maximum_ns, multiplier);
        let allowance = from_bounded_ns(retry_jitter_budget_ns(base_ns));
        let draw = self.jitter.extra(allowance);
        let delay = from_bounded_ns(retry_jittered_delay_ns(
            base_ns,
            maximum_ns,
            draw.as_nanos(),
        ));
        if retry_eviction_needed(
            self.entries.contains_key(&key),
            self.entries.len(),
            self.capacity,
        ) {
            // Eviction only permits an extra attempt. Custody lives elsewhere.
            let oldest = self.entries.first_key_value().and_then(|(_, first)| {
                let observations: Vec<_> = self
                    .entries
                    .values()
                    .map(|entry| remaining_ns(entry.observed, first.observed))
                    .collect();
                let index = retry_oldest_entry(&observations)?;
                self.entries.keys().nth(index).cloned()
            });
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        let now = self.clock.now();
        self.entries.insert(
            key,
            Entry {
                failures,
                next: now + delay,
                observed: now,
            },
        );
        (failures, delay)
    }
}

#[cfg(test)]
mod tests;
