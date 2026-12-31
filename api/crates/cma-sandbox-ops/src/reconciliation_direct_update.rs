//! The local direct-update queue preserves durable rediscovery and attempt budgets.
use crate::operation_rules::{
    direct_queue_finish, direct_queue_ingest, direct_timer_coordinate, direct_wakeup_index,
    DirectQueueFinish, DirectQueueIngest, DirectQueueProgress,
};
use layer2_core::SandboxId;
use std::{collections::BTreeMap, time::Duration};
use tokio::time::Instant;

pub const MAX_CONCURRENT_DIRECT_UPDATES: usize = 4;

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
    // formal: core — Project stored queue fields and normalize the stored timestamps through direct_timer_coordinate. | operation_rules::direct_timer_coordinate
    fn progress(&self, now: Instant) -> DirectQueueProgress {
        DirectQueueProgress {
            attempts: self.attempts,
            announced: self.first_attempt_recorded,
            deadline: instant_coordinate(self.deadline, now),
            wake: instant_coordinate(self.next_attempt_at, now),
        }
    }

    // formal: blocked — Apply the count and first-attempt decision from direct_update_attempt, then emit tracing | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
    pub fn record_attempt(&mut self) {
        let (attempts, announce) = crate::operation_rules::direct_update_attempt(
            self.attempts,
            self.first_attempt_recorded,
        );
        self.attempts = attempts;
        if announce {
            self.first_attempt_recorded = true;
            tracing::info!(
                target: "cma::sandbox::reconciliation::direct_update", parent: None,
                sandbox_id = %self.sandbox_id,
                request_id = %self.request_id,
                "runtime update direct admission first attempt"
            );
        }
    }

    // formal: blocked — Project Instant coordinates and apply the minimum supplied by direct_update_deadline | funding_reconciliation::direct_queue_keeps_exact_identity_and_exclusive_retry_deadline
    pub fn shorten_deadline(&mut self, elapsed: Duration, now: Instant) {
        let previous = self
            .deadline
            .checked_duration_since(now)
            .map(|remaining| remaining.as_nanos());
        if let Some(nanos) =
            crate::operation_rules::direct_update_deadline(elapsed.as_nanos(), previous)
        {
            self.deadline = now + Duration::from_nanos(nanos);
        }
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
    // formal: blocked — Observe actual keyed entry and clock coordinates, then apply direct_queue_ingest. | direct_update_budget::queue_full_coalesces_and_preserves_earliest_wakeup
    pub fn ingest(&mut self, hints: impl IntoIterator<Item = (SandboxId, String)>, now: Instant) {
        for (sandbox_id, request_id) in hints {
            let key = (sandbox_id.clone(), request_id.clone());
            let previous = self
                .entries
                .get(&key)
                .map(|entry| instant_coordinate(entry.next_attempt_at, now));
            match direct_queue_ingest(previous, self.entries.len()) {
                DirectQueueIngest::Keep => {}
                DirectQueueIngest::Wake => {
                    self.entries
                        .get_mut(&key)
                        .expect("observed queue entry")
                        .next_attempt_at = now
                }
                DirectQueueIngest::Full => {
                    tracing::warn!(
                        target: "cma::sandbox::reconciliation::direct_update", parent: None,
                        sandbox_id = %sandbox_id,
                        request_id = %request_id,
                        "runtime update direct admission queue full; relying on sweep rediscovery"
                    );
                }
                DirectQueueIngest::Insert { budget_ns } => {
                    self.entries.insert(
                        key,
                        TrackedUpdate {
                            sandbox_id,
                            request_id,
                            attempts: 0,
                            first_attempt_recorded: false,
                            deadline: now + Duration::from_nanos(budget_ns),
                            next_attempt_at: now,
                        },
                    );
                }
            }
        }
    }

    // formal: blocked — Observe deadlines in BTreeMap key order, then remove the exact row selected by direct_ready_index. | direct_update_budget::ready_selection_preserves_time_then_key_order
    pub fn pop_ready(&mut self, now: Instant) -> Option<TrackedUpdate> {
        let (keys, elapsed): (Vec<_>, Vec<_>) = self
            .entries
            .iter()
            .map(|(key, entry)| {
                (
                    key,
                    now.checked_duration_since(entry.next_attempt_at)
                        .map(|age| age.as_nanos()),
                )
            })
            .unzip();
        let index = crate::operation_rules::direct_ready_index(&elapsed)?;
        let key = (*keys[index]).clone();
        self.entries.remove(&key)
    }

    // formal: blocked — Project coordinates from the same sampled clock and return the row selected by direct_wakeup_index. | direct_update_budget::queue_full_coalesces_and_preserves_earliest_wakeup
    pub fn next_wakeup(&self) -> Option<Instant> {
        let now = Instant::now();
        let (times, coordinates): (Vec<_>, Vec<_>) = self
            .entries
            .values()
            .map(|entry| {
                (
                    entry.next_attempt_at,
                    instant_coordinate(entry.next_attempt_at, now),
                )
            })
            .unzip();
        direct_wakeup_index(&coordinates).map(|index| times[index])
    }

    // formal: blocked — Observe keyed queue state and Instant coordinates, then apply direct_queue_finish including exact deadline and wake selections. | direct_update_budget::queue_full_coalesces_and_preserves_earliest_wakeup
    pub fn finish(&mut self, result: DirectTaskResult) {
        let retry_at = match result.outcome {
            DirectAttemptOutcome::Deferred { retry_at } => Some(retry_at),
            DirectAttemptOutcome::Completed | DirectAttemptOutcome::Dropped => None,
        };
        let key = (
            result.entry.sandbox_id.clone(),
            result.entry.request_id.clone(),
        );
        let now = Instant::now();
        let previous = self.entries.get(&key).map(|entry| entry.progress(now));
        let plan = direct_queue_finish(
            result.entry.progress(now),
            retry_at.map(|retry| instant_coordinate(retry, now)),
            previous,
            self.entries.len(),
        );
        match plan {
            DirectQueueFinish::Ignore | DirectQueueFinish::Full => {}
            DirectQueueFinish::Expired => {
                tracing::info!(
                    target: "cma::sandbox::reconciliation::direct_update", parent: None,
                    sandbox_id = %result.entry.sandbox_id,
                    request_id = %result.entry.request_id,
                    attempts = result.entry.attempts,
                    "runtime update direct admission budget exhausted; leaving durable rediscovery"
                );
            }
            DirectQueueFinish::Insert => {
                let mut entry = result.entry;
                entry.next_attempt_at = retry_at.expect("selected deferred retry");
                self.entries.insert(key, entry);
            }
            DirectQueueFinish::Merge {
                attempts,
                announced,
                keep_deadline,
                keep_wake,
            } => {
                let existing = self.entries.get_mut(&key).expect("observed queue entry");
                existing.attempts = attempts;
                existing.first_attempt_recorded = announced;
                if !keep_deadline {
                    existing.deadline = result.entry.deadline;
                }
                if !keep_wake {
                    existing.next_attempt_at = retry_at.expect("selected deferred retry");
                }
            }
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

// formal: core — Observe the two Instant directions and forward the exact duration through direct_timer_coordinate. | operation_rules::direct_timer_coordinate
pub(crate) fn instant_coordinate(value: Instant, origin: Instant) -> i128 {
    match value.checked_duration_since(origin) {
        Some(after) => direct_timer_coordinate(after.as_secs(), after.subsec_nanos(), true),
        None => {
            let before = origin.duration_since(value);
            direct_timer_coordinate(before.as_secs(), before.subsec_nanos(), false)
        }
    }
}
