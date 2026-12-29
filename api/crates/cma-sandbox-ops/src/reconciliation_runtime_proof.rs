use layer3_adapter::RuntimeObservation;
use std::{collections::HashSet, time::Duration};
use tokio::time::Instant;

use crate::rules;

pub const RUNTIME_PROOF_AGE: Duration = Duration::from_secs(5);
const RELEASES_PER_PROOF: usize = 32;

pub struct RuntimeProof {
    live_sandboxes: HashSet<String>,
    exact_sandbox: Option<String>,
    valid_until: Instant,
    remaining: usize,
}

impl RuntimeProof {
    // formal: blocked — HashSet collection of provider observations and Tokio Instant expiry sample | public_runtime_proof_expires_and_cannot_be_reused_for_other_sandbox
    pub fn new(runtimes: Vec<RuntimeObservation>, started_at: Instant) -> Self {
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

    // formal: blocked — HashSet construction from presence and Tokio Instant expiry | public_runtime_proof_expires_and_cannot_be_reused_for_other_sandbox
    pub fn for_candidate(sandbox_id: String, present: bool, started_at: Instant) -> Self {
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

    // formal: core — Tokio Instant comparison and candidate scope projection | rules::proof_current
    pub fn is_current_for(&self, sandbox_id: &str) -> bool {
        rules::proof_current(
            self.remaining,
            self.remaining != 0 && Instant::now() < self.valid_until,
            self.exact_sandbox.as_deref(),
            sandbox_id,
        )
    }

    // formal: core — Tokio Instant expiry projection | rules::fleet_expired
    pub fn fleet_expired(&self) -> bool {
        rules::fleet_expired(
            self.exact_sandbox.as_deref(),
            self.exact_sandbox.is_none() && Instant::now() >= self.valid_until,
        )
    }

    // formal: core — Tokio Instant expiry projection | rules::candidate_expired
    pub fn candidate_expired(&self, sandbox_id: &str) -> bool {
        let exact = self.exact_sandbox.as_deref();
        rules::candidate_expired(
            self.remaining,
            exact,
            sandbox_id,
            self.remaining != 0 && exact == Some(sandbox_id) && Instant::now() >= self.valid_until,
        )
    }

    // formal: blocked — HashSet membership of provider inventory | public_runtime_proof_expires_and_cannot_be_reused_for_other_sandbox
    pub fn protects(&self, sandbox_id: &str) -> bool {
        self.live_sandboxes.contains(sandbox_id)
    }

    // formal: core — Production callers qualify nonzero proof capacity before use; the count is decremented by the proved function | rules::consume_proof_count
    pub fn consume(&mut self) {
        self.remaining = rules::consume_proof_count(self.remaining);
    }
}
