//! Definitions that move to `cma-core-store`.

use super::*;

/// A retained receiver predating major-operation leases starts at the same
/// wire fence as the first admitted major operation. Mongo binds its exact
/// absent lease, positive receiver epoch and independent maintenance grant.
pub(crate) const HISTORICAL_CREDENTIAL_WIRE_FENCE: u64 = 1;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct CredentialMaintenanceGrant {
    pub(crate) member: String,
    pub(crate) owner_epoch: i64,
    pub(crate) generation: i64,
    pub(crate) boot_id: String,
    pub(crate) write_fence: i64,
    pub(crate) lease_until_ms: i64,
}

#[derive(Clone, Copy)]
pub(crate) enum CredentialIssuanceFence<'a> {
    Create(&'a OperationContext),
    Revive(&'a OperationContext),
    Active(&'a CredentialMaintenanceGrant),
}

impl CredentialMaintenanceGrant {
    pub(crate) fn effect_keys(
        &self,
        sandbox: &Sandbox,
        generation: u64,
    ) -> Result<DeterministicKeyTree, SandboxStoreError> {
        let fence = u64::try_from(self.write_fence).map_err(unavailable)?;
        Ok(DeterministicKeyTree::new(
            sandbox.id.as_str(),
            format!("credential-maintenance:{generation}"),
            fence,
        ))
    }
}

pub(crate) fn retained_pending_requires_replacement(
    sandbox: &Sandbox,
) -> Result<bool, SandboxStoreError> {
    let Some(pending) = sandbox.credential.pending.as_ref() else {
        return Ok(false);
    };
    if sandbox.operation_lease().is_some()
        || !sandbox.credential.source.is_managed()
        || sandbox.credential.key_generation != pending.generation
        || sandbox
            .credential
            .current
            .as_ref()
            .is_some_and(|current| current.provider_key_id == pending.provider_key_id)
    {
        return Ok(false);
    }
    let effective_scope =
        layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(pending.grant_fingerprint != effective_scope)
}

pub(super) fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
