//! Restartable exports from an immutable disk without holding live writers.

use cma_sandbox_domain::background_checkpoint_records::{
    progress_successor, BackgroundCheckpointSource, BackgroundCheckpointWork,
};
use layer3_adapter::agent_sandbox::NativePoolClaimRequest;

use super::{
    RuntimeBinding, Sandbox, SandboxCheckpointRef, SandboxHome, SandboxModelError, SandboxStatus,
};

pub type SandboxBackgroundCheckpointPlan =
    cma_sandbox_domain::background_checkpoint_records::SandboxBackgroundCheckpointPlan<
        NativePoolClaimRequest,
    >;
pub use cma_sandbox_domain::background_checkpoint_records::SandboxBackgroundCheckpointProgress;
pub type SandboxBackgroundCheckpoint =
    cma_sandbox_domain::background_checkpoint_records::SandboxBackgroundCheckpoint<
        NativePoolClaimRequest,
    >;

impl BackgroundCheckpointSource<NativePoolClaimRequest> for Sandbox {
    fn checkpoint_sandbox_id(&self) -> &crate::SandboxId {
        &self.id
    }
    fn checkpoint_status(&self) -> SandboxStatus {
        self.status
    }
    fn checkpoint_has_in_flight_operation(&self) -> bool {
        self.in_flight_operation().is_some()
    }
    fn checkpoint_has_writer_hold(&self) -> bool {
        self.lifecycle.checkpoint_capture.is_some()
    }
    fn checkpoint_runtime(&self) -> Option<&RuntimeBinding> {
        self.runtime.as_ref()
    }
    fn checkpoint_home(&self) -> Option<&SandboxHome> {
        self.lifecycle.home.as_deref()
    }
    fn checkpoint_latest_epoch(&self) -> Option<u64> {
        self.lifecycle
            .checkpoints
            .latest
            .as_ref()
            .map(|row| row.epoch)
    }
    fn checkpoint_reserved_epoch(&self) -> u64 {
        self.lifecycle.checkpoint_epoch_high_water
    }
}

impl Sandbox {
    pub fn begin_background_checkpoint(
        &mut self,
        plan: SandboxBackgroundCheckpointPlan,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.lifecycle.background_checkpoint.is_some()
            || self.work.lease.is_some()
            || plan.snapshot.epoch != self.next_checkpoint_epoch()?
        {
            return Err(invalid());
        }
        let capture = SandboxBackgroundCheckpoint {
            plan,
            progress: SandboxBackgroundCheckpointProgress::default(),
            started_at: at.clone(),
            work: BackgroundCheckpointWork::new(at.clone()),
        };
        if !capture.source_is_current(self) {
            return Err(invalid());
        }
        let mut next = self.clone();
        next.lifecycle.checkpoint_epoch_high_water = capture.plan.snapshot.epoch;
        next.lifecycle.background_checkpoint = Some(Box::new(capture));
        self.publish_background_change(next, at)
    }

    pub fn claim_background_checkpoint(
        &mut self,
        holder: String,
        at: String,
        expires_at: String,
    ) -> Result<(), SandboxModelError> {
        let mut next = self.clone();
        next.lifecycle
            .background_checkpoint
            .as_mut()
            .ok_or_else(invalid)?
            .work
            .claim(holder, &at, expires_at)?;
        self.publish_background_change(next, at)
    }

    /// One provider result at a time; recorded allocation identities never change.
    pub fn advance_background_checkpoint(
        &mut self,
        progress: SandboxBackgroundCheckpointProgress,
        holder: &str,
        fence: u64,
        at: String,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self.require_background_claim(holder, fence, &at)?;
        if ready_at < at || !progress_successor(&capture.progress, &progress) {
            return Err(invalid());
        }
        let mut next = self.clone();
        let capture = next
            .lifecycle
            .background_checkpoint
            .as_mut()
            .ok_or_else(invalid)?;
        capture.progress = progress;
        capture.work.release(ready_at)?;
        self.publish_background_change(next, at)
    }

    pub fn publish_background_checkpoint(
        &mut self,
        checkpoint: SandboxCheckpointRef,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self.require_background_claim(holder, fence, &at)?;
        if !capture.source_is_current(self)
            || self.work.lease.is_some()
            || capture.progress.cancelled
            || capture.progress.published
        {
            return Err(invalid());
        }
        checkpoint.validate_export(
            &capture.export_request()?,
            capture.progress.uploaded.as_ref().ok_or_else(invalid)?,
        )?;
        let mut next = self.clone();
        next.lifecycle.checkpoints.publish(checkpoint)?;
        let capture = next
            .lifecycle
            .background_checkpoint
            .as_mut()
            .ok_or_else(invalid)?;
        capture.progress.published = true;
        capture.work.release(at.clone())?;
        self.publish_background_change(next, at)
    }

    pub fn complete_background_checkpoint_cleanup(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let capture = self.require_background_claim(holder, fence, &at)?;
        if !capture.progress.published && !capture.progress.cancelled {
            return Err(invalid());
        }
        let mut next = self.clone();
        next.lifecycle.background_checkpoint = None;
        self.publish_background_change(next, at)
    }

    fn require_background_claim(
        &self,
        holder: &str,
        fence: u64,
        at: &str,
    ) -> Result<&SandboxBackgroundCheckpoint, SandboxModelError> {
        self.validate()?;
        let capture = self
            .lifecycle
            .background_checkpoint
            .as_deref()
            .ok_or_else(invalid)?;
        if capture.work.lease.as_ref().is_none_or(|lease| {
            lease.holder != holder || lease.fence != fence || lease.expires_at.as_str() <= at
        }) {
            return Err(invalid());
        }
        Ok(capture)
    }

    fn publish_background_change(
        &mut self,
        mut next: Self,
        at: String,
    ) -> Result<(), SandboxModelError> {
        if crate::seconds_from_rfc3339(&at).is_none() || at < self.updated_at {
            return Err(invalid());
        }
        next.revision = self.revision.checked_add(1).ok_or_else(invalid)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.background_checkpoint")
}

#[cfg(test)]
#[path = "background_checkpoint_tests.rs"]
mod tests;
