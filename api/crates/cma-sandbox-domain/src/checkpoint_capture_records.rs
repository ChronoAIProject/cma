//! Durable writer debt and work custody within one checkpoint capture.

use serde::{Deserialize, Serialize};

use cma_types::{nonblank, seconds_from_rfc3339};

use crate::provision::SandboxWorkLease;
use crate::runtime_binding::{same_runtime_binding, RuntimeBinding};
use crate::status::SandboxStatus;
use crate::store::runtime_activity::order::activity_ids_ordered;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_capture_records_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SandboxCheckpointCapturePhase {
    Capture,
    ResumeWriters,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct CheckpointCaptureWork {
    pub ready_at: String,
    pub next_fence: u64,
    pub attempts: u32,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub lease: Option<SandboxWorkLease>,
}

impl SandboxCheckpointCapture {
    /// Release the current writer claim and schedule resumption on the same capture.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_writer_resume_rule(old(self), final(self), holder, fence, at, result)))]
    pub fn begin_writer_resume(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        if !self.work.owns(holder, fence) {
            return Err(invalid_capture());
        }
        self.phase = SandboxCheckpointCapturePhase::ResumeWriters;
        self.work.ready_at = at;
        self.work.attempts = 0;
        self.work.lease = None;
        Ok(())
    }
}

impl CheckpointCaptureWork {
    /// A claim is valid only for the original owner before its stored expiry.
    #[cfg_attr(verus_keep_ghost, verus_spec(live => ensures checkpoint_writer_claim_live_rule(self, holder, fence, now, live)))]
    pub fn writer_claim_is_live(&self, holder: &str, fence: u64, now: u64) -> bool {
        if !self.owns(holder, fence) {
            return false;
        }
        match &self.lease {
            Some(lease) => match seconds_from_rfc3339(lease.expires_at.as_str()) {
                Some(expires) => now < expires,
                None => false,
            },
            None => false,
        }
    }

    // formal: no decision — Preserve the supplied ready time and construct empty writer custody.
    pub fn new(ready_at: String) -> Self {
        Self {
            ready_at,
            next_fence: 1,
            attempts: 0,
            lease: None,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(due => ensures checkpoint_work_due_rule(self, now, due)))]
    pub fn is_due(&self, now: &str) -> bool {
        let now = now.as_bytes();
        !activity_ids_ordered(now, self.ready_at.as_str().as_bytes())
            && match &self.lease {
                None => true,
                Some(lease) => !activity_ids_ordered(now, lease.expires_at.as_str().as_bytes()),
            }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_work_claim_rule(old(self), final(self), holder, now, expires_at, result)))]
    pub fn claim(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<(), SandboxModelError> {
        if !nonblank(holder.as_str())
            || !activity_ids_ordered(now.as_bytes(), expires_at.as_str().as_bytes())
            || !self.is_due(now)
        {
            return Err(invalid_capture());
        }
        let fence = self.next_fence;
        let Some(next_fence) = fence.checked_add(1) else {
            return Err(invalid_capture());
        };
        self.next_fence = next_fence;
        self.lease = Some(SandboxWorkLease {
            holder,
            fence,
            expires_at,
        });
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures checkpoint_work_owner_rule(self, holder, fence, owned)))]
    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        match &self.lease {
            None => false,
            Some(lease) => lease.holder.as_str() == holder && lease.fence == fence,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_work_retry_rule(old(self), final(self), holder, fence, ready_at, result)))]
    pub fn retry(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        if !self.owns(holder, fence) {
            return Err(invalid_capture());
        }
        let Some(attempts) = self.attempts.checked_add(1) else {
            return Err(invalid_capture());
        };
        self.attempts = attempts;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}


/// Require a live capture lease and a strictly later, valid replacement expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures checkpoint_writer_renewal_rule(status, phase, updated_at, lease, at, replacement, allowed)))]
pub fn checkpoint_writer_can_renew(
    status: SandboxStatus,
    phase: SandboxCheckpointCapturePhase,
    updated_at: &str,
    lease: &SandboxWorkLease,
    at: &str,
    replacement: &str,
) -> bool {
    matches!(status, SandboxStatus::Active)
        && matches!(phase, SandboxCheckpointCapturePhase::Capture)
        && !activity_ids_ordered(at.as_bytes(), updated_at.as_bytes())
        && activity_ids_ordered(at.as_bytes(), lease.expires_at.as_str().as_bytes())
        && activity_ids_ordered(lease.expires_at.as_str().as_bytes(), replacement.as_bytes())
        && seconds_from_rfc3339(replacement).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == (SandboxModelError::InvalidValue { field: "sandbox.checkpoint_capture" })))]
fn invalid_capture() -> SandboxModelError {
    SandboxModelError::InvalidValue { field: "sandbox.checkpoint_capture" }
}

/// Preserve the exact foreground capture, including the outstanding writer work.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures checkpoint_capture_preservation_rule(current, next, equal)))]
pub fn checkpoint_capture_preserved(
    current: Option<&SandboxCheckpointCapture>,
    next: Option<&SandboxCheckpointCapture>,
) -> bool {
    match (current, next) {
        (None, None) => true,
        (Some(current), Some(next)) => {
            let current_work = &current.work;
            let next_work = &next.work;
            let same_lease = match (&current_work.lease, &next_work.lease) {
                (None, None) => true,
                (Some(current), Some(next)) => {
                    current.holder.as_str() == next.holder.as_str()
                        && current.fence == next.fence
                        && current.expires_at.as_str() == next.expires_at.as_str()
                }
                _ => false,
            };
            current.capture_id.as_str() == next.capture_id.as_str()
                && current.started_at.as_str() == next.started_at.as_str()
                && same_runtime_binding(&current.runtime, &next.runtime)
                && current.checkpoint_epoch == next.checkpoint_epoch
                && current.phase as u8 == next.phase as u8
                && current_work.ready_at.as_str() == next_work.ready_at.as_str()
                && current_work.next_fence == next_work.next_fence
                && current_work.attempts == next_work.attempts
                && same_lease
        }
        _ => false,
    }
}

/// Preserve the foreground capture and the independent epoch and completion record on ordinary saves.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures checkpoint_save_metadata_rule(current_capture, next_capture, current_epoch, next_epoch, current_completion, next_completion, allowed)))]
pub fn checkpoint_save_metadata_preserved(
    current_capture: Option<&SandboxCheckpointCapture>,
    next_capture: Option<&SandboxCheckpointCapture>,
    current_epoch: u64,
    next_epoch: u64,
    current_completion: Option<&str>,
    next_completion: Option<&str>,
) -> bool {
    current_epoch == next_epoch
        && checkpoint_capture_preserved(current_capture, next_capture)
        && match (current_completion, next_completion) {
            (None, None) => true,
            (Some(current), Some(next)) => current == next,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const PERIODIC_CHECKPOINT_COOLDOWN_SECONDS: u64 = 120;

/// Keep the historical distinction between an absent completion and a malformed stored time.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures checkpoint_cooldown_rule(now, completed, ready)))]
pub fn checkpoint_cooldown_elapsed(now: Option<u64>, completed: Option<Option<u64>>) -> bool {
    let Some(now) = now else {
        return false;
    };
    match completed {
        None => true,
        Some(Some(completed)) => match completed.checked_add(PERIODIC_CHECKPOINT_COOLDOWN_SECONDS) {
            Some(ready) => now >= ready,
            None => false,
        },
        Some(None) => false,
    }
}

/// A retained writer hold prevents Agent or Workspace admission even on an active Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures checkpoint_admission_rule(status, capture, allowed)))]
pub fn checkpoint_allows_admission(
    status: SandboxStatus,
    capture: Option<&SandboxCheckpointCapture>,
) -> bool {
    matches!(status, SandboxStatus::Active) && capture.is_none()
}

/// Read the original capture when its writer still owns the claim at the observation time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_checkpoint_capture_rule(capture, holder, fence, at, result)))]
pub fn live_checkpoint_capture<'a>(
    capture: Option<&'a SandboxCheckpointCapture>,
    holder: &str,
    fence: u64,
    at: &str,
) -> Option<&'a SandboxCheckpointCapture> {
    let now = seconds_from_rfc3339(at)?;
    let capture = capture?;
    if capture.work.writer_claim_is_live(holder, fence, now) {
        Some(capture)
    } else {
        None
    }
}
