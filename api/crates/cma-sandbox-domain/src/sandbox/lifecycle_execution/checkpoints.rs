use super::*;
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Allocate the next checkpoint epoch without mutating checkpoint history.
    pub fn next_checkpoint_epoch(&self) -> Result<u64, SandboxModelError> {
        self.validate()?;
        self.lifecycle
            .checkpoints
            .latest
            .as_ref()
            .map_or(0, |checkpoint| checkpoint.epoch)
            .max(self.lifecycle.checkpoint_epoch_high_water)
            .checked_add(1)
            .ok_or_else(invalid_execution)
    }

    /// Publish a periodic checkpoint without changing active lifecycle work.
    pub fn publish_opportunistic_checkpoint(
        &mut self,
        checkpoint: SandboxCheckpointRef,
        at: String,
    ) -> Result<SandboxCheckpointPublication, SandboxModelError> {
        if self.status != SandboxStatus::Active
            || self.runtime.is_none()
            || self.in_flight_operation().is_some()
            || self.lifecycle.background_checkpoint.is_some()
            || self.work.lease.is_some()
            || checkpoint.epoch != self.next_checkpoint_epoch()?
            || cma_types::seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid_execution());
        }
        let expected_revision = self.revision.checked_add(1).ok_or_else(invalid_execution)?;
        let mut next = self.clone();
        let publication = next.lifecycle.checkpoints.publish(checkpoint)?;
        if !matches!(publication, SandboxCheckpointPublication::Published { .. }) {
            return Err(invalid_execution());
        }
        next.revision = expected_revision;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(publication)
    }
}
