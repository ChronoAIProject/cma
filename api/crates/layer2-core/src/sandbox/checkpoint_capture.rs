//! Durable writer-hold debt for checkpoints that leave a Sandbox running.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{RuntimeBinding, Sandbox, SandboxModelError, SandboxStatus, SandboxWorkLease};

const PERIODIC_CHECKPOINT_COOLDOWN_SECONDS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxCheckpointCapturePhase {
    Capture,
    ResumeWriters,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCheckpointCapture {
    pub authority: CheckpointCaptureAuthority,
    pub runtime: RuntimeBinding,
    pub checkpoint_epoch: u64,
    pub phase: SandboxCheckpointCapturePhase,
    pub work: CheckpointCaptureWork,
}

/// Persisted identity for releasing a predecessor writer hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointCaptureAuthority {
    pub operation_id: String,
    pub generation: u64,
    pub requested_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer_resume_token: Option<String>,
    #[serde(default)]
    pub writer_resume_generation: u64,
}

impl CheckpointCaptureAuthority {
    fn expected_writer_resume_token(&self) -> String {
        let identity = if self.writer_resume_generation == 0 {
            self.operation_id.clone()
        } else {
            format!(
                "{}:writer-hold:{}",
                self.operation_id, self.writer_resume_generation
            )
        };
        format!("{:x}", Sha256::digest(identity.as_bytes()))
    }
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
    pub fn is_due(&self, now: &str) -> bool {
        self.ready_at.as_str() <= now
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at.as_str() <= now)
    }

    fn claim(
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

    pub(crate) fn owns(&self, holder: &str, fence: u64) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.holder == holder && lease.fence == fence)
    }

    fn retry(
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

impl Sandbox {
    /// Only a confirmed writer release starts the next periodic capture's cooldown.
    pub fn checkpoint_capture_cooldown_elapsed(&self, at: &str) -> bool {
        let Some(now) = crate::seconds_from_rfc3339(at) else {
            return false;
        };
        self.lifecycle
            .checkpoint_capture_completed_at
            .as_deref()
            .is_none_or(|completed| {
                crate::seconds_from_rfc3339(completed)
                    .and_then(|completed| {
                        completed.checked_add(PERIODIC_CHECKPOINT_COOLDOWN_SECONDS)
                    })
                    .is_some_and(|ready| now >= ready)
            })
    }

    pub fn accepts_agent_and_workspace_admission(&self) -> bool {
        self.status == SandboxStatus::Active && self.lifecycle.checkpoint_capture.is_none()
    }

    /// Generic writes preserve the independently acquired checkpoint authority.
    pub fn validate_checkpoint_capture_successor(
        &self,
        next: &Sandbox,
    ) -> Result<(), SandboxModelError> {
        if self.lifecycle.background_checkpoint != next.lifecycle.background_checkpoint
            || self.lifecycle.checkpoint_epoch_high_water
                != next.lifecycle.checkpoint_epoch_high_water
            || self.lifecycle.checkpoint_capture != next.lifecycle.checkpoint_capture
            || self.lifecycle.checkpoint_capture_completed_at
                != next.lifecycle.checkpoint_capture_completed_at
        {
            return Err(invalid_capture());
        }
        Ok(())
    }

    pub fn claim_checkpoint_capture(
        &mut self,
        holder: String,
        at: String,
        lease_expires_at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        let mut next = self.clone();
        next.lifecycle
            .checkpoint_capture
            .as_mut()
            .ok_or_else(invalid_capture)?
            .work
            .claim(holder, &at, lease_expires_at)?;
        self.publish_capture_change(next, at)
    }

    pub fn renew_checkpoint_capture(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
        lease_expires_at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self.require_checkpoint_capture_claim(holder, fence, &at)?;
        let lease = capture.work.lease.as_ref().ok_or_else(invalid_capture)?;
        if self.status != SandboxStatus::Active
            || capture.phase != SandboxCheckpointCapturePhase::Capture
            || at < self.updated_at
            || at >= lease.expires_at
            || lease_expires_at <= lease.expires_at
            || crate::seconds_from_rfc3339(&lease_expires_at).is_none()
        {
            return Err(invalid_capture());
        }
        let mut next = self.clone();
        next.lifecycle
            .checkpoint_capture
            .as_mut()
            .ok_or_else(invalid_capture)?
            .work
            .lease
            .as_mut()
            .ok_or_else(invalid_capture)?
            .expires_at = lease_expires_at;
        self.publish_capture_change(next, at)
    }

    /// Persist the abort/release phase before sending the writer-resume request.
    pub fn require_checkpoint_writer_resume(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.require_checkpoint_capture_claim(holder, fence, &at)?;
        let mut next = self.clone();
        next.resume_checkpoint_capture(holder, fence, at.clone())?;
        self.publish_capture_change(next, at)
    }

    pub fn complete_checkpoint_writer_resume(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self.require_checkpoint_capture_claim(holder, fence, &at)?;
        let completed = crate::seconds_from_rfc3339(&at).ok_or_else(invalid_capture)?;
        if capture.phase != SandboxCheckpointCapturePhase::ResumeWriters
            || crate::seconds_from_rfc3339(&self.updated_at).is_none_or(|latest| completed < latest)
            || crate::seconds_from_rfc3339(&capture.authority.requested_at)
                .is_none_or(|requested| completed < requested)
            || self
                .lifecycle
                .checkpoint_capture_completed_at
                .as_deref()
                .and_then(crate::seconds_from_rfc3339)
                .is_some_and(|previous| completed < previous)
        {
            return Err(invalid_capture());
        }
        let mut next = self.clone();
        next.lifecycle.checkpoint_capture = None;
        next.lifecycle.checkpoint_capture_completed_at = Some(at.clone());
        self.publish_capture_change(next, at)
    }

    pub fn retry_checkpoint_capture(
        &mut self,
        ready_at: String,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.require_checkpoint_capture_claim(holder, fence, &at)?;
        if crate::seconds_from_rfc3339(&ready_at).is_none() {
            return Err(invalid_capture());
        }
        let mut next = self.clone();
        next.lifecycle
            .checkpoint_capture
            .as_mut()
            .ok_or_else(invalid_capture)?
            .work
            .retry(holder, fence, ready_at)?;
        self.publish_capture_change(next, at)
    }

    pub(super) fn validate_checkpoint_capture(&self) -> Result<(), SandboxModelError> {
        let Some(capture) = self.lifecycle.checkpoint_capture.as_ref() else {
            return Ok(());
        };
        let authority = &capture.authority;
        let token = authority.expected_writer_resume_token();
        if authority.operation_id
            != format!(
                "sandbox-lifecycle-v1:{}:{}",
                self.id.as_str(),
                authority.generation
            )
            || authority.generation == 0
            || authority.generation >= self.lifecycle.next_authority
            || authority.writer_resume_token.as_deref() != Some(token.as_str())
            || crate::seconds_from_rfc3339(&authority.requested_at).is_none()
            || capture.checkpoint_epoch == 0
            || self.runtime.as_ref() != Some(&capture.runtime)
            || !matches!(
                self.status,
                SandboxStatus::Active | SandboxStatus::Retiring | SandboxStatus::Failed
            )
            || capture.work.next_fence == 0
            || crate::seconds_from_rfc3339(&capture.work.ready_at).is_none()
            || capture.work.lease.as_ref().is_some_and(|lease| {
                lease.holder.trim().is_empty()
                    || lease.fence == 0
                    || lease.fence >= capture.work.next_fence
                    || crate::seconds_from_rfc3339(&lease.expires_at).is_none()
            })
        {
            return Err(invalid_capture());
        }
        Ok(())
    }

    fn require_checkpoint_capture_claim(
        &self,
        holder: &str,
        fence: u64,
        at: &str,
    ) -> Result<&SandboxCheckpointCapture, SandboxModelError> {
        self.validate()?;
        let now = crate::seconds_from_rfc3339(at).ok_or_else(invalid_capture)?;
        let capture = self
            .lifecycle
            .checkpoint_capture
            .as_ref()
            .ok_or_else(invalid_capture)?;
        let lease = capture.work.lease.as_ref().ok_or_else(invalid_capture)?;
        if !capture.work.owns(holder, fence)
            || crate::seconds_from_rfc3339(&lease.expires_at).is_none_or(|expires| now >= expires)
        {
            return Err(invalid_capture());
        }
        Ok(capture)
    }

    fn resume_checkpoint_capture(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self
            .lifecycle
            .checkpoint_capture
            .as_mut()
            .ok_or_else(invalid_capture)?;
        if !capture.work.owns(holder, fence) {
            return Err(invalid_capture());
        }
        capture.phase = SandboxCheckpointCapturePhase::ResumeWriters;
        capture.work.ready_at = at;
        capture.work.attempts = 0;
        capture.work.lease = None;
        Ok(())
    }

    fn publish_capture_change(
        &mut self,
        mut next: Sandbox,
        at: String,
    ) -> Result<(), SandboxModelError> {
        if crate::seconds_from_rfc3339(&at).is_none() {
            return Err(invalid_capture());
        }
        next.revision = self.revision.checked_add(1).ok_or_else(invalid_capture)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

const fn invalid_capture() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.checkpoint_capture")
}

#[cfg(test)]
/// Reconstruct a row written before online capture admission was retired.
pub(super) fn seed_historical_capture(value: &mut Sandbox, at: &str) {
    assert!(value.lifecycle.checkpoint_capture.is_none());
    let generation = value.lifecycle.next_authority;
    let mut authority = CheckpointCaptureAuthority {
        operation_id: format!("sandbox-lifecycle-v1:{}:{generation}", value.id.as_str()),
        generation,
        requested_at: at.into(),
        writer_resume_token: None,
        writer_resume_generation: 0,
    };
    authority.writer_resume_token = Some(authority.expected_writer_resume_token());
    value.lifecycle.next_authority = generation.checked_add(1).unwrap();
    value.lifecycle.checkpoint_capture = Some(SandboxCheckpointCapture {
        authority,
        runtime: value.runtime.clone().unwrap(),
        checkpoint_epoch: value.next_checkpoint_epoch().unwrap(),
        phase: SandboxCheckpointCapturePhase::Capture,
        work: CheckpointCaptureWork {
            ready_at: at.into(),
            next_fence: 1,
            attempts: 0,
            lease: None,
        },
    });
    value.revision += 1;
    value.updated_at = at.into();
    value.validate().unwrap();
}

#[cfg(test)]
#[path = "checkpoint_capture_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "checkpoint_capture_cooldown_tests.rs"]
mod cooldown_tests;

#[cfg(test)]
#[path = "checkpoint_capture_legacy_tests.rs"]
mod legacy_tests;
