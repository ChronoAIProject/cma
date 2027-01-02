use super::*;

// formal: blocked — Serialize the admission scope for the revival write guard. | cross-crate call | cma-auth proves consent_targets::key_scope, retirement_custody::revival and retirement_custody::generation_floor. CMA digests the ordered scope and encodes the generation and write guard as BSON. | store::sandbox_mongo_integration_tests::released_runtime_revival_tests::revive_successor_tests::cleared_connection_uses_only_revised_services_for_consent_and_mint
pub(super) fn revive_credential_condition(
    sandbox: &Sandbox,
    generation: u64,
) -> Result<Document, CredentialCustodyError> {
    let credential = &sandbox.credential;
    let scope = crate::sandbox::credential_key_scope(sandbox);
    let guard = cma_auth::retirement_custody::revival(
        &credential.source,
        &scope.services,
        scope.connection.as_ref(),
        credential
            .service_scope
            .as_ref()
            .map(|s| s.credential_generation_floor),
        credential
            .service_grants
            .last()
            .map(|g| g.credential_generation_floor),
        generation,
    );
    let scope_sha256 = layer2_core::profiles::content_digest(&guard.scope).map_err(unavailable)?;
    let admitted = doc! {
        "generation": i64::try_from(guard.generation).map_err(unavailable)?,
        "scope_sha256": scope_sha256,
    };
    Ok(doc! {
        "owner": sandbox.owner.as_str(),
        "record.credential": bson::serialize_to_document(credential).map_err(unavailable)?,
        "$expr": { "$eq": ["$op_revive_credential_renewal", { "$literal": admitted }] },
    })
}
