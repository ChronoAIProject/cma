//! Correlate resume phases and provider waits without logging runtime names.
use crate::RuntimeHandle;
use sha2::{Digest, Sha256};
use std::time::Instant;

pub(super) fn identity_digest(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

pub(crate) struct ResumeTiming {
    last: Instant,
    runtime_digest: String,
}

impl ResumeTiming {
    pub(crate) fn new(runtime: &RuntimeHandle) -> Self {
        Self {
            last: Instant::now(),
            runtime_digest: identity_digest(&runtime.0),
        }
    }

    pub(crate) fn completed(&mut self, phase: &'static str) {
        let now = Instant::now();
        tracing::info!(
            phase,
            runtime_digest = self.runtime_digest,
            elapsed_ms = now.duration_since(self.last).as_millis(),
            "Native resume phase completed"
        );
        self.last = now;
    }
}
