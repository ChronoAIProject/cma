use super::*;

// formal: blocked — Serialize the admission scope for the revival write guard. | cross-crate call | cma-auth proves consent_targets::key_scope. CMA hashes the original source, the selected services and connection, and the generation floor. | store::sandbox_mongo_integration_tests::released_runtime_revival_tests::revive_successor_tests::cleared_connection_uses_only_revised_services_for_consent_and_mint
pub(super) fn revive_credential_condition(
    sandbox: &Sandbox,
    generation: u64,
) -> Result<Document, CredentialCustodyError> {
    let credential = &sandbox.credential;
    let scope = crate::sandbox::credential_key_scope(sandbox);
    let scope_sha256 = layer2_core::profiles::content_digest(&(
        &credential.source,
        scope.services,
        scope.connection,
        credential.service_access_generation_floor(),
    ))
    .map_err(unavailable)?;
    let admitted = doc! {
        "generation": i64::try_from(generation).map_err(unavailable)?,
        "scope_sha256": scope_sha256,
    };
    Ok(doc! {
        "owner": sandbox.owner.as_str(),
        "record.credential": bson::serialize_to_document(credential).map_err(unavailable)?,
        "$expr": { "$eq": ["$op_revive_credential_renewal", { "$literal": admitted }] },
    })
}
