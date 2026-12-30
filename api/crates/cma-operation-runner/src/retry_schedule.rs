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

// formal: blocked — Rebuild Duration from the bounded nanosecond result. | exponential_delays_and_jitter_are_bounded_even_for_hostile_policy_output
fn from_bounded_ns(nanos: u128) -> Duration {
    let second = 1_000_000_000;
    Duration::new((nanos / second) as u64, (nanos % second) as u32)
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
    // formal: blocked — Project one random draw from a UUID into the caller's millisecond budget. | production_jitter_never_exceeds_its_supplied_budget
    fn extra(&self, maximum: Duration) -> Duration {
        let random = uuid::Uuid::new_v4().as_u128() as u64;
        Duration::from_millis(random % (maximum.as_millis() as u64 + 1))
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

    // formal: blocked — Read the retained entry, draw jitter and apply the schedule to the BTreeMap. | exponential_delays_and_jitter_are_bounded_even_for_hostile_policy_output
    pub fn failed(&mut self, key: K) -> (u32, Duration) {
        self.prune();
        if self.capacity == 0 {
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
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.observed)
                .map(|(key, _)| key.clone())
            {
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
