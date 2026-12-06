//! Bounded per-Agent retry wakes scheduled from explicit Retry outcomes.
use std::collections::BTreeMap;
use std::time::Duration;

use layer2_core::AgentId;
use tokio::time::Instant;

use super::Candidate;

const MAX_RETRY_WAKES: usize = 1024;
const MIN_WAKE_DELAY: Duration = Duration::from_millis(50);
const MAX_WAKE_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(super) struct RetryWake {
    pub(super) candidate: Candidate,
    pub(super) reason: &'static str,
    pub(super) submitted_at: Instant,
    pub(super) ready_at: Instant,
}

#[derive(Default)]
pub(super) struct RetryWakes {
    entries: BTreeMap<AgentId, RetryWake>,
}

impl RetryWakes {
    pub(super) fn schedule(
        &mut self,
        candidate: &Candidate,
        reason: &'static str,
        delay: Duration,
    ) {
        let id = &candidate.id;
        if !self.entries.contains_key(id) && self.entries.len() >= MAX_RETRY_WAKES {
            return;
        }
        let submitted_at = Instant::now();
        let bounded = delay.clamp(MIN_WAKE_DELAY, MAX_WAKE_DELAY);
        self.entries.insert(
            id.clone(),
            RetryWake {
                candidate: candidate.clone(),
                reason,
                submitted_at,
                ready_at: submitted_at + bounded,
            },
        );
    }

    pub(super) fn finish(&mut self, id: &AgentId) {
        self.entries.remove(id);
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(super) fn pending(&self, id: &AgentId) -> bool {
        self.entries.contains_key(id)
    }

    pub(super) fn next(&self) -> Option<Instant> {
        self.entries.values().map(|entry| entry.ready_at).min()
    }

    pub(super) fn take_due(&mut self) -> Option<RetryWake> {
        let now = Instant::now();
        let id = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.ready_at <= now)
            .min_by_key(|(_, entry)| entry.ready_at)
            .map(|(id, _)| id.clone())?;
        self.entries.remove(&id)
    }
}

pub(super) fn earliest_wake(first: Option<Instant>, second: Option<Instant>) -> Option<Instant> {
    match (first, second) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
pub(super) fn fixture_candidate(id: AgentId, placement_revision: u64) -> Candidate {
    let sandbox_id = layer2_core::SandboxId("sandbox-test".into());
    Candidate {
        id,
        shard_id: layer2_core::sandbox_shard_id(sandbox_id.as_str()),
        sandbox_id,
        placement_revision,
    }
}
