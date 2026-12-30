//! Bound process-local pacing of stale acquisition for the same pending Agent work.
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use layer2_core::sandbox::{store::PendingAgentWork, AgentStatus};
use layer2_core::AgentId;
use tokio::time::Instant;

use super::acquisition_rules::{
    acquisition_cache_full, acquisition_delay_seconds, acquisition_tracking, acquisition_waiting,
};

const FORGET_AFTER: Duration = Duration::from_secs(120);

struct Entry {
    work: PendingAgentWork,
    delay_seconds: u64,
    retry_at: Instant,
    forget_at: Instant,
}

#[derive(Default)]
pub struct Backoff(Mutex<HashMap<AgentId, Entry>>);

impl Backoff {
    // formal: blocked — Obtain the same guarded map after logging a poisoned lock. | std::sync::Mutex and tracing | The map is the state for the public backoff rules. | acquisition_backoff::seed_only_delays_a_second_observation_of_the_same_work
    fn entries(&self) -> MutexGuard<'_, HashMap<AgentId, Entry>> {
        self.0.lock().unwrap_or_else(|error| {
            tracing::error!("Agent ownership acquisition backoff was poisoned");
            error.into_inner()
        })
    }

    // formal: blocked — Forget an expired observation and report whether an Agent still has a tracked entry. | std::collections::HashMap and tokio::time::Instant | acquisition_tracking proves the absence and deadline decision. | acquisition_backoff::seed_only_delays_a_second_observation_of_the_same_work
    pub fn tracking(&self, id: &AgentId, now: Instant) -> bool {
        let mut entries = self.entries();
        let Some(entry) = entries.get(id) else {
            return false;
        };
        if acquisition_tracking(true, now < entry.forget_at) {
            return true;
        }
        entries.remove(id);
        false
    }

    // formal: blocked — Pace only identical pending Agent work under the unexpired retry window. | PendingAgentWork structural equality, Mutex<HashMap> and tokio::time::Instant | acquisition_waiting proves both conditions. | acquisition_backoff::seed_only_delays_a_second_observation_of_the_same_work
    pub fn waiting(&self, id: &AgentId, work: &PendingAgentWork, now: Instant) -> bool {
        self.entries()
            .get(id)
            .is_some_and(|entry| acquisition_waiting(&entry.work == work, now < entry.retry_at))
    }

    // formal: blocked — Record a stale observation and evict the oldest tracked item at capacity. | Mutex<HashMap>, tokio::time::Instant ordering and tracing | The cache capacity and recurrence are proved before selecting a retained deadline. | acquisition_backoff::caps_delay_and_evicts_the_oldest_observation
    pub fn stale(&self, id: &AgentId, work: PendingAgentWork, sampled_before: bool, now: Instant) {
        let mut entries = self.entries();
        let previous = entries.remove(id);
        if acquisition_cache_full(entries.len()) {
            let oldest = entries
                .iter()
                .min_by_key(|(_, entry)| entry.forget_at)
                .map(|(agent, _)| agent.clone());
            if let Some(oldest) = oldest {
                entries.remove(&oldest);
            }
        }
        let control = matches!(
            work.status,
            AgentStatus::Stopping | AgentStatus::Restarting | AgentStatus::Deleting
        );
        let previous_seconds = previous
            .filter(|entry| entry.work == work && now < entry.forget_at)
            .map(|entry| entry.delay_seconds);
        let delay_seconds = acquisition_delay_seconds(sampled_before, control, previous_seconds);
        let delay = Duration::from_secs(delay_seconds);
        if !delay.is_zero() {
            tracing::debug!(
                status = ?work.status,
                operation = ?work.operation.as_ref().map(|(kind, _, _, _)| kind),
                delay_ms = delay.as_millis() as u64,
                "Delayed repeated stale Agent ownership acquisition"
            );
        }
        entries.insert(
            id.clone(),
            Entry {
                work,
                delay_seconds,
                retry_at: now + delay,
                forget_at: now + FORGET_AFTER,
            },
        );
    }

    // formal: blocked — Return the exact pending work for every unelapsed retry window in Agent ID order. | Mutex<HashMap>, BTreeMap and tokio::time::Instant | The timer applies the same proved retry-window predicate. | acquisition_backoff::caps_delay_and_evicts_the_oldest_observation
    pub fn cooling(&self, now: Instant) -> BTreeMap<AgentId, PendingAgentWork> {
        self.entries()
            .iter()
            .filter(|(_, entry)| acquisition_waiting(true, now < entry.retry_at))
            .map(|(id, entry)| (id.clone(), entry.work.clone()))
            .collect()
    }

    // formal: blocked — Remove only the exact tracked Agent entry after a successful acquisition. | Mutex<HashMap> removal | The public boundary checks that the selected entry is removed. | acquisition_backoff::seed_only_delays_a_second_observation_of_the_same_work
    pub fn clear(&self, id: &AgentId) {
        self.entries().remove(id);
    }
}
