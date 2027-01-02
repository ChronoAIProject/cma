//! Preserve an exact failed allocation separately from its retained source.
use super::{
    Sandbox, SandboxModelError, SandboxRuntimeProvisionReservation, SandboxStoreError,
    SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoverySnapshot,
    SandboxUnpublishedRecoveryState,
};

impl SandboxUnpublishedRecoverySnapshot {
    /// Only the complete empty-child stalled-loss snapshot may inspect this
    /// additional provider authority. A high-water number alone grants nothing.
    pub fn recovery_provision_reservation(
        &self,
    ) -> Result<Option<&SandboxRuntimeProvisionReservation>, SandboxStoreError> {
        self.validate()?;
        Ok(if self.sandbox.failed_unpublished_provision() {
            self.sandbox
                .lifecycle
                .failed_provision
                .as_ref()
                .map(|failed| &failed.reservation)
        } else {
            self.sandbox
                .stalled_unpublished_revival()
                .then_some(self.sandbox.lifecycle.runtime_provision.as_ref())
                .flatten()
        })
    }
}

impl SandboxUnpublishedRecoveryProof {
    pub(super) fn validate_reserved_provision(
        &self,
        snapshot: &SandboxUnpublishedRecoverySnapshot,
    ) -> Result<(), SandboxStoreError> {
        self.validate_observed_provision(snapshot)?;
        if let Some(reservation) = &self.reserved_provision {
            if snapshot.recovery_provision_reservation()? != Some(reservation)
                || !snapshot.agents.is_empty()
                || self.boot_id.is_some()
                || !self.runtime_process_absent
                || !self.conversations.is_empty()
                || reservation.generation <= self.runtime_generation
            {
                return Err(SandboxStoreError::InvalidTransaction(
                    "recovery allocation does not match its exact failed reservation",
                ));
            }
        }
        Ok(())
    }
}

impl SandboxUnpublishedRecoveryState {
    // formal: blocked — Preserve the original reservation and exact preceding operation. | Runner and model boundary | Check the observed allocation first, then compare the stored operation and floor through image_recovery_predecessor and image_recovery_floor. | sandbox::unpublished_recovery::tests::reservation::reserved_recovery_preserves_original_binding_and_carries_exact_old_operation
    pub(super) fn validate_reserved_provision_for(
        &self,
        sandbox: &Sandbox,
    ) -> Result<(), SandboxModelError> {
        use cma_operation_runner::fenced_timeout::image_update_rules::{
            image_recovery_floor, image_recovery_predecessor,
        };
        self.validate_observed_provision_for(sandbox)?;
        let reservation = self.proof.reserved_provision.as_ref();
        if !image_recovery_predecessor(
            reservation.map(|held| held.operation_id.as_str()),
            self.reserved_predecessor.as_ref(),
            sandbox.in_flight_operation(),
        ) || reservation.is_some_and(|held| {
            !image_recovery_floor(
                held.generation,
                self.proof.runtime_generation,
                sandbox.lifecycle.runtime_generation_high_water,
                self.quiescence.is_some(),
                self.proof.boot_id.is_some(),
                self.proof.runtime_process_absent,
                self.proof.conversations.len(),
            )
        }) {
            return Err(invalid());
        }
        Ok(())
    }
}

const fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.unpublished_runtime_recovery.reserved_provision")
}
