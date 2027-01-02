use super::*;

pub(super) fn admitted(services: &[ServiceId]) -> Result<String, CredentialError> {
    layer2_core::profiles::content_digest(&services).map_err(|_| CredentialError::Uncertain)
}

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
    if !matches!(intent.identity, IssuanceIdentity::Prepared { .. })
        || intent.original_fence != operation.lease.originating_fence()
        || authority.generation != intent.generation
        || authority.issued_at != intent.created_at
        || layer2_core::seconds_from_rfc3339(&authority.expires_at)
            .is_none_or(|expiry| expiry <= now)
        || authority.grant_fingerprint != admitted(&sandbox.credential.effective_reaches())?
    {
        return Err(CredentialError::Uncertain);
    }
    Ok(material)
}
