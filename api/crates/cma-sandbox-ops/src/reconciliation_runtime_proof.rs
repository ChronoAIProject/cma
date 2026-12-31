use layer3_adapter::RuntimeObservation;
use std::time::Duration;
use tokio::time::Instant;

use crate::{
    rules,
    runtime_proof_rules::{
        release_status, runtime_proof_lifetime_secs, ReleaseRequest, RuntimeProofScope,
    },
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

    // formal: core — Sample the monotonic deadline comparison and apply the exact candidate, capacity and freshness test. | runtime_proof_rules::release_status
    pub fn is_current_for(&self, sandbox_id: &str) -> bool {
        release_status(
            self.remaining,
            Instant::now() < self.valid_until,
            self.scope.candidate(),
            ReleaseRequest::Use(sandbox_id),
        )
    }

    // formal: core — Sample deadline and project scope for the exact fleet expiration decision. | runtime_proof_rules::release_status
    pub fn fleet_expired(&self) -> bool {
        let candidate = self.scope.candidate();
        release_status(
            self.remaining,
            Instant::now() < self.valid_until,
            candidate,
            ReleaseRequest::FleetExpired,
        )
    }

    // formal: core — Sample deadline and project actual candidate custody for the exact directed expiration decision. | runtime_proof_rules::release_status
    pub fn candidate_expired(&self, sandbox_id: &str) -> bool {
        let candidate = self.scope.candidate();
        release_status(
            self.remaining,
            Instant::now() < self.valid_until,
            candidate,
            ReleaseRequest::CandidateExpired(sandbox_id),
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
