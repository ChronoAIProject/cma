use layer3_adapter::RuntimeObservation;
use std::{collections::HashSet, time::Duration};
use tokio::time::Instant;

pub(in crate::sandbox::reconciliation) const RUNTIME_PROOF_AGE: Duration = Duration::from_secs(5);
const RELEASES_PER_PROOF: usize = 32;

pub(in crate::sandbox::reconciliation) struct RuntimeProof {
    live_sandboxes: HashSet<String>,
    exact_sandbox: Option<String>,
    valid_until: Instant,
    remaining: usize,
}

impl RuntimeProof {
    pub(in crate::sandbox::reconciliation) fn new(
        runtimes: Vec<RuntimeObservation>,
        started_at: Instant,
    ) -> Self {
        Self {
            live_sandboxes: runtimes
                .into_iter()
                .map(|runtime| runtime.sandbox_id)
                .collect(),
            exact_sandbox: None,
            valid_until: started_at + RUNTIME_PROOF_AGE,
            remaining: RELEASES_PER_PROOF,
        }
    }

    pub(in crate::sandbox::reconciliation) fn for_candidate(
        sandbox_id: String,
        present: bool,
        started_at: Instant,
    ) -> Self {
        let live_sandboxes = if present {
            HashSet::from([sandbox_id.clone()])
        } else {
            HashSet::new()
        };
        Self {
            live_sandboxes,
            exact_sandbox: Some(sandbox_id),
            valid_until: started_at + RUNTIME_PROOF_AGE,
            remaining: 1,
        }
    }

    pub(in crate::sandbox::reconciliation) fn is_current_for(&self, sandbox_id: &str) -> bool {
        self.remaining != 0
            && Instant::now() < self.valid_until
            && self
                .exact_sandbox
                .as_deref()
                .is_none_or(|exact| exact == sandbox_id)
    }

    pub(in crate::sandbox::reconciliation) fn fleet_expired(&self) -> bool {
        self.exact_sandbox.is_none() && Instant::now() >= self.valid_until
    }

    pub(in crate::sandbox::reconciliation) fn candidate_expired(&self, sandbox_id: &str) -> bool {
        self.remaining != 0
            && self.exact_sandbox.as_deref() == Some(sandbox_id)
            && Instant::now() >= self.valid_until
    }

    pub(in crate::sandbox::reconciliation) fn protects(&self, sandbox_id: &str) -> bool {
        self.live_sandboxes.contains(sandbox_id)
    }

    pub(in crate::sandbox::reconciliation) fn consume(&mut self) {
        self.remaining -= 1;
    }
}
