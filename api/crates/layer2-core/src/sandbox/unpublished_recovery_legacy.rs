//! Explicit recovery of a failed retained allocation whose prior operation was lost.
//! The ceiling bounds a separately proved allocation; it never recreates an operation.
use super::{
    Sandbox, SandboxModelError, SandboxStoreError, SandboxUnpublishedRecoveryProof,
    SandboxUnpublishedRecoverySnapshot, SandboxUnpublishedRecoveryState,
};

use cma_sandbox_domain::custom_runtime_authority::{
    legacy_recovery_coordinates, LegacyRecoveryCoordinates,
};

impl Sandbox {
    /// Preselection only. A trusted verifier must prove the exact current allocation,
    /// same home, and process absence; admission must fence the complete empty child set.
    // formal: blocked — Qualify the original failed allocation before checking retained Home eligibility. | Sandbox model checks | Use cma_sandbox_domain::custom_runtime_authority::legacy_recovery_coordinates and the existing retained runtime eligibility gate. | sandbox::unpublished_recovery::tests::legacy::legacy_empty_allocation_uses_fresh_proof_without_inventing_old_operation
    pub fn legacy_unpublished_allocation(&self) -> bool {
        legacy_recovery_coordinates(LegacyRecoveryCoordinates {
            status: self.status,
            has_runtime: self.runtime.is_some(),
            has_operation: self.in_flight_operation().is_some(),
            has_work_lease: self.work.lease.is_some(),
            failure_class: self.failure.as_ref().map(|failure| failure.class.as_str()),
            has_failed_provision: self.lifecycle.failed_provision.is_some(),
            has_runtime_provision: self.lifecycle.runtime_provision.is_some(),
            has_home_recovery: self.lifecycle.home_recovery.is_some(),
            has_checkpoint: self.lifecycle.checkpoint_capture.is_some(),
            has_recovery: self.lifecycle.unpublished_recovery.is_some(),
            recovery_attempted: self.lifecycle.unpublished_recovery_attempted,
            suspended_generation: self
                .lifecycle
                .suspended_runtime
                .as_ref()
                .and_then(|source| source.provision_generation),
            high_water: self.lifecycle.runtime_generation_high_water,
        }) && self.supports_retained_runtime_update()
    }

    pub(super) fn unpublished_allocation_source(&self) -> bool {
        self.stalled_unpublished_revival()
            || self.failed_unpublished_provision()
            || self.legacy_unpublished_allocation()
    }
}

impl SandboxUnpublishedRecoveryProof {
    pub(super) fn validate_observed_provision(
        &self,
        snapshot: &SandboxUnpublishedRecoverySnapshot,
    ) -> Result<(), SandboxStoreError> {
        if snapshot.sandbox.legacy_unpublished_allocation() {
            if self.observed_provision_generation
                != Some(snapshot.sandbox.lifecycle.runtime_generation_high_water)
                || self.reserved_provision.is_some()
                || !snapshot.agents.is_empty()
                || self.boot_id.is_some()
                || !self.runtime_process_absent
                || !self.conversations.is_empty()
            {
                return Err(refused());
            }
        } else if self.observed_provision_generation.is_some() {
            return Err(refused());
        }
        Ok(())
    }
}

impl SandboxUnpublishedRecoveryState {
    // formal: blocked — Validate the observed allocation before inspecting a saved reservation. | Runner and model boundary | Apply image_recovery_floor to the retained source, provider observation and actual high water. | sandbox::unpublished_recovery::tests::legacy::legacy_empty_allocation_uses_fresh_proof_without_inventing_old_operation
    pub(super) fn validate_observed_provision_for(
        &self,
        sandbox: &Sandbox,
    ) -> Result<(), SandboxModelError> {
        use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_floor;
        if let Some(generation) = self.proof.observed_provision_generation {
            if self.proof.reserved_provision.is_some()
                || !image_recovery_floor(
                    generation,
                    self.proof.runtime_generation,
                    sandbox.lifecycle.runtime_generation_high_water,
                    self.quiescence.is_some(),
                    self.proof.boot_id.is_some(),
                    self.proof.runtime_process_absent,
                    self.proof.conversations.len(),
                )
            {
                return Err(SandboxModelError::invalid_value(
                    "sandbox.unpublished_runtime_recovery.observed_provision_generation",
                ));
            }
        }
        Ok(())
    }
}

fn refused() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("lost allocation requires independent current authority")
}
