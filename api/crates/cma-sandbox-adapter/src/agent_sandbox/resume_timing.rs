//! Correlate resume phases and provider waits without logging runtime names.
use cma_runtime_wire::runtime::RuntimeHandle;
use sha2::{Digest, Sha256};
use std::time::Instant;

// formal: no decision — Hash the supplied opaque identifier and encode its digest.
pub fn identity_digest(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

pub struct ResumeTiming {
    last: Instant,
    runtime_digest: String,
}

impl ResumeTiming {
    // formal: no decision — Read the starting instant and preserve the supplied Runtime correlation.
    pub fn new(runtime: &RuntimeHandle) -> Self {
        Self {
            last: Instant::now(),
            runtime_digest: identity_digest(&runtime.0),
        }
    }

    // formal: no decision — Log elapsed time and record the next monotonic baseline.
    pub fn completed(&mut self, phase: &'static str) {
        let now = Instant::now();
        tracing::info!(
            target: "layer3_adapter::agent_sandbox::resume_timing",
            phase,
            runtime_digest = self.runtime_digest,
            elapsed_ms = now.duration_since(self.last).as_millis(),
            "Native resume phase completed"
        );
        self.last = now;
    }
}
