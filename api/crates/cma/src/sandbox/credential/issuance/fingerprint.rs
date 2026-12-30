use super::*;
use cma_sandbox_ops::credential_material_rules::{material_digest_matches, replayed_material};

pub(super) use cma_sandbox_ops::credential_fingerprint::admitted;

pub(super) fn replay_material(
    material: CredentialMaterial,
    sandbox: &Sandbox,
    grant: &IssuanceGrant<'_>,
    intent: &CredentialIssuance,
    now: SystemTime,
) -> Result<CredentialMaterial, CredentialError> {
    let material = owned_material(material, sandbox)?;
    let IssuanceGrant::Admitted {
        fence:
            CredentialIssuanceFence::Create(operation) | CredentialIssuanceFence::Revive(operation),
        ..
    } = grant
    else {
        return Ok(material);
    };

    let authority = &material.authority;
    let now = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| CredentialError::Uncertain)?
        .as_secs();
    if !replayed_material(
        matches!(intent.identity, IssuanceIdentity::Prepared { .. }),
        intent.original_fence,
        operation.lease.originating_fence(),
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
