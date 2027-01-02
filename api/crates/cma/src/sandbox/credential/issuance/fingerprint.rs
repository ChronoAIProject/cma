use super::*;

pub(super) fn admitted(services: &[ServiceId]) -> Result<String, CredentialError> {
    layer2_core::profiles::content_digest(&services).map_err(|_| CredentialError::Uncertain)
}

// formal: blocked — Check the admitted fingerprint on replay after the identity, fence and lifetime checks. | cross-crate call | cma-auth proves consent_targets::key_scope. CMA hashes its untranslated services. | store::sandbox_mongo_integration_tests::released_runtime_revival_tests::revive_successor_tests::cleared_connection_uses_only_revised_services_for_consent_and_mint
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
        || authority.grant_fingerprint
            != admitted(&owner_tokens::credential_key_scope(sandbox).services)?
    {
        return Err(CredentialError::Uncertain);
    }
    Ok(material)
}
