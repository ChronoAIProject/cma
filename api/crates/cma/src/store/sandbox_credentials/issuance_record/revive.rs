use super::*;

pub(super) fn revive_credential_condition(
    sandbox: &Sandbox,
    generation: u64,
) -> Result<Document, CredentialCustodyError> {
    let credential = &sandbox.credential;
    let scope_sha256 = layer2_core::profiles::content_digest(&(
        &credential.source,
        credential.effective_reaches(),
        credential.selected_connection(),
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
