use std::time::SystemTime;

use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{sandbox::Sandbox, ServiceId};

use crate::credential_material::{CredentialError, CredentialIssuance, CredentialMaterial};
use crate::credential_material_rules::{material_digest_matches, replayed_material};

// formal: blocked — Hash the unchanged admitted service list using the existing canonical digest | credential_material::replayed_material_rule
pub fn admitted(services: &[ServiceId]) -> Result<String, CredentialError> {
    layer2_core::profiles::content_digest(&services).map_err(|_| CredentialError::Uncertain)
}

// formal: core — Recheck custody, then apply the original origin, generation, time and scope checks to an admitted Create or Revive replay | credential_material_rules::replayed_material
pub fn replay_material(
    material: CredentialMaterial,
    sandbox: &Sandbox,
    admitted_lease: Option<&ActiveOpLease>,
    intent: &CredentialIssuance,
    now: SystemTime,
) -> Result<CredentialMaterial, CredentialError> {
    let material = material.into_owned_by(sandbox)?;
    let Some(lease) = admitted_lease else {
        return Ok(material);
    };

    let authority = &material.authority;
    let now = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| CredentialError::Uncertain)?
        .as_secs();
    if !replayed_material(
        &intent.identity,
        intent.original_fence,
        lease.originating_fence(),
        authority.generation,
        intent.generation,
        &authority.issued_at,
        &intent.created_at,
        layer2_core::seconds_from_rfc3339(&authority.expires_at),
        now,
    ) || !material_digest_matches(
        &authority.grant_fingerprint,
        &admitted(&sandbox.credential.effective_reaches())?,
    ) {
        return Err(CredentialError::Uncertain);
    }
    Ok(material)
}
