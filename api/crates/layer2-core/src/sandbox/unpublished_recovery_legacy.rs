//! Explicit recovery of a failed retained allocation whose prior operation was lost.
//! The ceiling bounds a separately proved allocation; it never recreates an operation.
use super::{
    Sandbox, SandboxStatus, SandboxStoreError, SandboxUnpublishedRecoveryProof,
    SandboxUnpublishedRecoverySnapshot,
};

impl Sandbox {
    /// Preselection only. A trusted verifier must prove the exact current allocation,
    /// same home, and process absence; admission must fence the complete empty child set.
    pub fn legacy_unpublished_allocation(&self) -> bool {
        self.status == SandboxStatus::Failed
            && self.runtime.is_none()
            && self.in_flight_operation().is_none()
            && self.work.lease.is_none()
            && self
                .failure
                .as_ref()
                .is_some_and(|f| f.class == "provisioning_failed")
            && self.lifecycle.failed_provision.is_none()
            && self.lifecycle.runtime_provision.is_none()
            && self.lifecycle.home_recovery.is_none()
            && self.lifecycle.checkpoint_capture.is_none()
            && self.lifecycle.unpublished_recovery.is_none()
            && !self.lifecycle.unpublished_recovery_attempted
            && self
                .lifecycle
                .suspended_runtime
                .as_ref()
                .is_some_and(|source| {
                    source.provision_generation.is_some_and(|generation| {
                        generation > 0 && generation < self.lifecycle.runtime_generation_high_water
                    })
                })
            && self.supports_retained_runtime_update()
    }

    pub(super) fn unpublished_allocation_source(&self) -> bool {
        self.stalled_unpublished_revival()
            || self.failed_unpublished_provision()
            || self.legacy_unpublished_allocation()
    }
}

pub(super) fn validate_observed_provision(
    proof: &SandboxUnpublishedRecoveryProof,
    snapshot: &SandboxUnpublishedRecoverySnapshot,
) -> Result<(), SandboxStoreError> {
    if snapshot.sandbox.legacy_unpublished_allocation() {
        if proof.observed_provision_generation
            != Some(snapshot.sandbox.lifecycle.runtime_generation_high_water)
            || proof.reserved_provision.is_some()
            || !snapshot.agents.is_empty()
            || proof.boot_id.is_some()
            || !proof.runtime_process_absent
            || !proof.conversations.is_empty()
        {
            return Err(refused());
        }
    } else if proof.observed_provision_generation.is_some() {
        return Err(refused());
    }
    Ok(())
}

fn refused() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("lost allocation requires independent current authority")
}
