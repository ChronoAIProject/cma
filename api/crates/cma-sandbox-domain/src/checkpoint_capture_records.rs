//! Durable writer debt and work custody within one checkpoint capture.

use serde::{Deserialize, Serialize};

use crate::provision::SandboxWorkLease;
use crate::runtime_binding::RuntimeBinding;
use crate::SandboxModelError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxCheckpointCapturePhase {
    Capture,
    ResumeWriters,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCheckpointCapture {
    /// Stable writer-release identity across renewal, retry and takeover.
    pub capture_id: String,
    pub started_at: String,
    pub runtime: RuntimeBinding,
    pub checkpoint_epoch: u64,
    pub phase: SandboxCheckpointCapturePhase,
    pub work: CheckpointCaptureWork,
}

/// Scheduling for a capture is carried by the capture record itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointCaptureWork {
    pub ready_at: String,
    pub next_fence: u64,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<SandboxWorkLease>,
}

impl CheckpointCaptureWork {
    // formal: open — Prove the default fence, empty retained lease, and supplied ready time.
    pub fn new(ready_at: String) -> Self {
        Self {
            ready_at,
            next_fence: 1,
            attempts: 0,
            lease: None,
        }
    }

    // formal: open — Prove the retained ready and lease expiry order.
    pub fn is_due(&self, now: &str) -> bool {
        self.ready_at.as_str() <= now
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at.as_str() <= now)
    }

    // formal: open — Prove holder and timing precedence, checked successor fence, and the recorded lease.
    pub fn claim(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<(), SandboxModelError> {
        if holder.trim().is_empty() || expires_at.as_str() <= now || !self.is_due(now) {
            return Err(invalid_capture());
        }
        let fence = self.next_fence;
        self.next_fence = fence.checked_add(1).ok_or_else(invalid_capture)?;
        self.lease = Some(SandboxWorkLease {
            holder,
            fence,
            expires_at,
        });
        Ok(())
    }

    // formal: open — Prove the incumbent holder and exact fence equality.
    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.holder == holder && lease.fence == fence)
    }

    // formal: open — Prove owner fencing, checked attempt succession and the exact retry frame.
    pub fn retry(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        if !self.owns(holder, fence) {
            return Err(invalid_capture());
        }
        self.attempts = self.attempts.checked_add(1).ok_or_else(invalid_capture)?;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}

fn invalid_capture() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.checkpoint_capture")
}
