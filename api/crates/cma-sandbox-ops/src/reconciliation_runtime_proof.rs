use layer3_adapter::RuntimeObservation;
use std::time::Duration;
use tokio::time::Instant;

use crate::{
    rules,
    runtime_proof_rules::{runtime_proof_lifetime_secs, RuntimeProofScope},
};

pub const RUNTIME_PROOF_AGE: Duration = Duration::from_secs(runtime_proof_lifetime_secs());

pub struct RuntimeProof {
    scope: RuntimeProofScope,
    valid_until: Instant,
    remaining: usize,
}

impl RuntimeProof {
    // formal: blocked — Tokio Instant supplies the five-second deadline; RuntimeProofScope::fleet and release_capacity prove exact inventory and fleet release count | public_runtime_proof_expires_and_cannot_be_reused_for_other_sandbox
    pub fn new(runtimes: Vec<RuntimeObservation>, started_at: Instant) -> Self {
        let scope = RuntimeProofScope::fleet(
            runtimes
                .into_iter()
                .map(|runtime| runtime.sandbox_id)
                .collect(),
        );
        Self {
            remaining: scope.release_capacity(),
            scope,
            valid_until: started_at + RUNTIME_PROOF_AGE,
        }
    }

    // formal: blocked — Tokio Instant supplies the five-second deadline; RuntimeProofScope::for_candidate and release_capacity prove exact directed protection and capacity | public_runtime_proof_expires_and_cannot_be_reused_for_other_sandbox
    pub fn for_candidate(sandbox_id: String, present: bool, started_at: Instant) -> Self {
        let scope = RuntimeProofScope::for_candidate(sandbox_id, present);
        Self {
            remaining: scope.release_capacity(),
            scope,
            valid_until: started_at + RUNTIME_PROOF_AGE,
        }
    }

    // formal: core — Tokio Instant comparison and candidate scope projection | rules::proof_current
    pub fn is_current_for(&self, sandbox_id: &str) -> bool {
        rules::proof_current(
            self.remaining,
            self.remaining != 0 && Instant::now() < self.valid_until,
            self.scope.candidate(),
            sandbox_id,
        )
    }

    // formal: core — Tokio Instant expiry projection | rules::fleet_expired
    pub fn fleet_expired(&self) -> bool {
        let exact = self.scope.candidate();
        rules::fleet_expired(exact, exact.is_none() && Instant::now() >= self.valid_until)
    }

    // formal: core — Tokio Instant expiry projection | rules::candidate_expired
    pub fn candidate_expired(&self, sandbox_id: &str) -> bool {
        let exact = self.scope.candidate();
        rules::candidate_expired(
            self.remaining,
            exact,
            sandbox_id,
            self.remaining != 0 && exact == Some(sandbox_id) && Instant::now() >= self.valid_until,
        )
    }

    // formal: core — Match the actual Sandbox ID in the recorded proof scope | runtime_proof_rules::RuntimeProofScope::protects
    pub fn protects(&self, sandbox_id: &str) -> bool {
        self.scope.protects(sandbox_id)
    }

    // formal: core — Production callers qualify nonzero proof capacity before use; the count is decremented by the proved function | rules::consume_proof_count
    pub fn consume(&mut self) {
        self.remaining = rules::consume_proof_count(self.remaining);
    }
}
