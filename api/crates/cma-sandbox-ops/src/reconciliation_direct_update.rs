//! The local direct-update queue preserves durable rediscovery and attempt budgets.
use layer2_core::SandboxId;
use std::{collections::BTreeMap, time::Duration};
use tokio::time::Instant;

pub const MAX_CONCURRENT_DIRECT_UPDATES: usize = 4;
const DIRECT_ADMISSION_BUDGET: Duration = Duration::from_secs(60);
const MAX_TRACKED_REQUESTS: usize = 1024;

#[derive(Debug)]
pub struct TrackedUpdate {
    pub sandbox_id: SandboxId,
    pub request_id: String,
    attempts: u32,
    first_attempt_recorded: bool,
    deadline: Instant,
    next_attempt_at: Instant,
}

impl TrackedUpdate {
    // formal: blocked — Saturated attempt count and first-attempt-only diagnostic | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
    pub fn record_attempt(&mut self) {
        self.attempts = self.attempts.saturating_add(1);
        if !self.first_attempt_recorded {
            self.first_attempt_recorded = true;
            tracing::info!(
                target: "cma::sandbox::reconciliation::direct_update", parent: None,
                sandbox_id = %self.sandbox_id,
                request_id = %self.request_id,
                "runtime update direct admission first attempt"
            );
        }
    }

    // formal: blocked — Duration and Instant update keep the earliest admission deadline | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
    pub fn shorten_deadline(&mut self, elapsed: Duration, now: Instant) {
        let remaining = DIRECT_ADMISSION_BUDGET.saturating_sub(elapsed);
        self.deadline = self.deadline.min(now + remaining);
    }

    // formal: no decision — Return stored attempt count
    pub fn attempts(&self) -> u32 {
        self.attempts
    }
}

#[derive(Debug)]
pub enum DirectAttemptOutcome {
    Completed,
    Deferred { retry_at: Instant },
    Dropped,
}

pub struct DirectTaskResult {
    pub entry: TrackedUpdate,
    pub outcome: DirectAttemptOutcome,
}

#[derive(Default)]
pub struct DirectUpdateQueue {
    entries: BTreeMap<(SandboxId, String), TrackedUpdate>,
}

impl DirectUpdateQueue {
    // formal: blocked — BTreeMap deduplication, bounded tracking and exact ready time updates | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
    pub fn ingest(&mut self, hints: impl IntoIterator<Item = (SandboxId, String)>, now: Instant) {
        for (sandbox_id, request_id) in hints {
            let key = (sandbox_id.clone(), request_id.clone());
            if let Some(existing) = self.entries.get_mut(&key) {
                if existing.next_attempt_at > now {
                    existing.next_attempt_at = now;
                }
                continue;
            }
            if self.entries.len() >= MAX_TRACKED_REQUESTS {
                tracing::warn!(
                    target: "cma::sandbox::reconciliation::direct_update", parent: None,
                    sandbox_id = %sandbox_id,
                    request_id = %request_id,
                    "runtime update direct admission queue full; relying on sweep rediscovery"
                );
                continue;
            }
            self.entries.insert(
                key,
                TrackedUpdate {
                    sandbox_id,
                    request_id,
                    attempts: 0,
                    first_attempt_recorded: false,
                    deadline: now + DIRECT_ADMISSION_BUDGET,
                    next_attempt_at: now,
                },
            );
        }
    }

    // formal: blocked — BTreeMap minimum due time with stable key order, then remove that exact request | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
    pub fn pop_ready(&mut self, now: Instant) -> Option<TrackedUpdate> {
        let key = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.next_attempt_at <= now)
            .min_by_key(|(_, entry)| entry.next_attempt_at)
            .map(|(key, _)| key.clone())?;
        self.entries.remove(&key)
    }

    // formal: blocked — BTreeMap minimum next-attempt timestamp | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
    pub fn next_wakeup(&self) -> Option<Instant> {
        self.entries
            .values()
            .map(|entry| entry.next_attempt_at)
            .min()
    }

    // formal: blocked — Legacy Instant retry deadline and BTreeMap merge preserve earlier deadlines and larger attempt counts | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
    pub fn finish(&mut self, result: DirectTaskResult) {
        let DirectAttemptOutcome::Deferred { retry_at } = result.outcome else {
            return;
        };
        if retry_at >= result.entry.deadline {
            tracing::info!(
                target: "cma::sandbox::reconciliation::direct_update", parent: None,
                sandbox_id = %result.entry.sandbox_id,
                request_id = %result.entry.request_id,
                attempts = result.entry.attempts,
                "runtime update direct admission budget exhausted; leaving durable rediscovery"
            );
            return;
        }
        let key = (
            result.entry.sandbox_id.clone(),
            result.entry.request_id.clone(),
        );
        let mut entry = result.entry;
        entry.next_attempt_at = retry_at;
        if let Some(existing) = self.entries.get_mut(&key) {
            existing.attempts = existing.attempts.max(entry.attempts);
            existing.first_attempt_recorded |= entry.first_attempt_recorded;
            existing.deadline = existing.deadline.min(entry.deadline);
            existing.next_attempt_at = existing.next_attempt_at.min(retry_at);
            return;
        }
        if self.entries.len() < MAX_TRACKED_REQUESTS {
            self.entries.insert(key, entry);
        }
    }
}

// formal: blocked — Instant and tracing effects apply the proved direct retry schedule | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
pub fn defer(entry: &TrackedUpdate, now: Instant, reason: &'static str) -> DirectAttemptOutcome {
    let delay = Duration::from_millis(crate::operation_rules::direct_retry(entry.attempts));
    let retry_at = now + delay;
    tracing::info!(
        target: "cma::sandbox::reconciliation::direct_update", parent: None,
        sandbox_id = %entry.sandbox_id,
        request_id = %entry.request_id,
        attempt = entry.attempts,
        reason,
        retry_delay_ms = delay.as_millis() as u64,
        "runtime update direct admission deferred"
    );
    DirectAttemptOutcome::Deferred { retry_at }
}
