//! Preserve an exact failed allocation separately from its retained source.
use super::{
    SandboxRuntimeProvisionReservation, SandboxStoreError, SandboxUnpublishedRecoveryProof,
    SandboxUnpublishedRecoverySnapshot,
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

pub(super) fn validate_reserved_provision(
    proof: &SandboxUnpublishedRecoveryProof,
    snapshot: &SandboxUnpublishedRecoverySnapshot,
) -> Result<(), SandboxStoreError> {
    super::unpublished_recovery_legacy::validate_observed_provision(proof, snapshot)?;
    if let Some(reservation) = &proof.reserved_provision {
        if snapshot.recovery_provision_reservation()? != Some(reservation)
            || !snapshot.agents.is_empty()
            || proof.boot_id.is_some()
            || !proof.runtime_process_absent
            || !proof.conversations.is_empty()
            || reservation.generation <= proof.runtime_generation
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "recovery allocation does not match its exact failed reservation",
            ));
        }
    }
    Ok(())
}
