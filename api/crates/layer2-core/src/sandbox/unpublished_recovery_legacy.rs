//! Explicit recovery of a failed retained allocation whose prior operation was lost.
//! The ceiling bounds a separately proved allocation; it never recreates an operation.
use super::{
    Sandbox, SandboxStatus, SandboxStoreError, SandboxUnpublishedRecoveryProof,
    SandboxUnpublishedRecoverySnapshot,
};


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
