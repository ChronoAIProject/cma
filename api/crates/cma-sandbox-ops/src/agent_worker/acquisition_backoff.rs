//! Process-local pacing for repeated stale acquisition of the same pending work.
use layer2_core::sandbox::store::PendingAgentWork;
use layer2_core::sandbox::AgentStatus;
use layer2_core::AgentId;
use std::collections::BTreeMap;
use std::{collections::HashMap, sync::Mutex, time::Duration};
use tokio::time::Instant;

const FORGET_AFTER: Duration = Duration::from_secs(120);
const MAX_ENTRIES: usize = 1024;

struct Entry {
    work: PendingAgentWork,
    delay_seconds: u64,
    retry_at: Instant,
    forget_at: Instant,
}

#[derive(Default)]
pub struct Backoff(Mutex<HashMap<AgentId, Entry>>);

impl Backoff {
    // formal: blocked — Mutex poisoning recovery reports error and returns guarded map | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<AgentId, Entry>> {
        self.0.lock().unwrap_or_else(|error| {
            tracing::error!(target: "cma::sandbox::agent_worker::acquisition_backoff", "Agent ownership acquisition backoff was poisoned");
            error.into_inner()
        })
    }

    // formal: blocked — Mutex HashMap and Tokio Instant expiry remove the tracked observation | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    pub fn tracking(&self, id: &AgentId, now: Instant) -> bool {
        let mut entries = self.entries();
        if entries.get(id).is_some_and(|entry| now >= entry.forget_at) {
            entries.remove(id);
        }
        entries.contains_key(id)
    }

    // formal: blocked — Legacy PendingAgentWork equality and Tokio retry deadline | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    pub fn waiting(&self, id: &AgentId, work: &PendingAgentWork, now: Instant) -> bool {
        self.entries()
            .get(id)
            .is_some_and(|entry| &entry.work == work && now < entry.retry_at)
    }

    // formal: blocked — Mutex map and oldest-entry eviction, exact same work and clock observations feed the proved delay | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    pub fn stale(&self, id: &AgentId, work: PendingAgentWork, sampled_before: bool, now: Instant) {
        let mut entries = self.entries();
        let previous = entries.remove(id);
        if entries.len() >= MAX_ENTRIES {
            // Evict the oldest observation when every slot is occupied.
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.forget_at)
                .map(|(agent, _)| agent.clone())
            {
                entries.remove(&oldest);
            }
        }
        let control = matches!(
            work.status,
            AgentStatus::Stopping | AgentStatus::Restarting | AgentStatus::Deleting
        );
        let previous_delay = previous
            .filter(|entry| entry.work == work && now < entry.forget_at)
            .map(|entry| entry.delay_seconds);
        let delay_seconds =
            crate::operation_rules::acquisition_delay(sampled_before, previous_delay, control);
        let delay = Duration::from_secs(delay_seconds);
        if !delay.is_zero() {
            tracing::debug!(
                target: "cma::sandbox::agent_worker::acquisition_backoff", status = ?work.status,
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

    // formal: blocked — Mutex map and Tokio clock filter return exact still cooling work | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    pub fn cooling(&self, now: Instant) -> BTreeMap<AgentId, PendingAgentWork> {
        self.entries()
            .iter()
            .filter(|(_, entry)| now < entry.retry_at)
            .map(|(id, entry)| (id.clone(), entry.work.clone()))
            .collect()
    }

    // formal: blocked — Remove exact Agent key from Mutex protected map | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    pub fn clear(&self, id: &AgentId) {
        self.entries().remove(id);
    }
}
