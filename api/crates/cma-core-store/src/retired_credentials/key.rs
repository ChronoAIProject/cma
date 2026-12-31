//! Remove the stored rows of one retired provider key.

use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::doc;
use mongodb::{ClientSession, Collection};

use super::identity::{
    credential_id, retirement_material_projection, revocation_id, ProviderKeyCheck,
    RetirementMaterial, RevocationDocument,
};
use super::rules::{
    retired_credential_delete_applied, retired_credential_material_matches,
    retired_credential_revocation_matches,
};
use super::RetiredCredentialError;

/// The provider key that a retired Sandbox no longer needs.
pub struct RetiredKey<'a> {
    pub sandbox: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub key: &'a str,
    pub generation: Option<u64>,
    pub sealed_generation: Option<u64>,
    pub connection_ref: Option<&'a str>,
}

// formal: core — Remove the only stored credential with the exact key, generation and connection, then its revocation, on the caller's session. | retired_credentials::rules::retired_credential_material_matches
pub async fn delete_retired_key(
    session: &mut ClientSession,
    materials: &Collection<RetirementMaterial>,
    revocations: &Collection<RevocationDocument>,
    retired: &RetiredKey<'_>,
    provider_key: ProviderKeyCheck,
) -> Result<(), RetiredCredentialError> {
    let sandbox = retired.sandbox.as_str();
    let identity = doc! {"sandbox_id": sandbox, "provider_key_id": retired.key};
    let query = match retired.sealed_generation {
        Some(generation) => {
            doc! {"$or": [identity, doc! {"_id": credential_id(retired.sandbox, generation)}]}
        }
        None => identity,
    };
    let mut rows = materials
        .find(query)
        .projection(retirement_material_projection())
        .limit(2)
        .session(&mut *session)
        .await?;
    if let Some(row) = rows.next(&mut *session).await.transpose()? {
        let current = row.qualify(retired.sandbox, retired.owner, provider_key)?;
        let another = rows.next(&mut *session).await.transpose()?.is_some();
        if !retired_credential_material_matches(
            another,
            &row.provider_key_id,
            retired.key,
            current,
            retired.generation,
            row.matches_connection(retired.connection_ref),
        ) {
            return Err(RetiredCredentialError::Custody);
        }
        let deleted = materials
            .delete_one(doc! {
                "_id": row.id, "owner": retired.owner.as_str(), "sandbox_id": sandbox,
                "provider_key_id": retired.key, "generation": row.generation,
            })
            .session(&mut *session)
            .await?;
        acknowledged(deleted.deleted_count)?;
    }
    delete_revocation(session, revocations, retired, provider_key).await
}

// formal: core — Remove the only revocation of the exact key when its generation is known. | retired_credentials::rules::retired_credential_revocation_matches
async fn delete_revocation(
    session: &mut ClientSession,
    revocations: &Collection<RevocationDocument>,
    retired: &RetiredKey<'_>,
    provider_key: ProviderKeyCheck,
) -> Result<(), RetiredCredentialError> {
    let sandbox = retired.sandbox.as_str();
    let id = revocation_id(retired.sandbox, retired.key);
    let mut rows = revocations
        .find(doc! {"$or": [
            doc! {"sandbox_id": sandbox, "provider_key_id": retired.key},
            doc! {"_id": &id},
        ]})
        .limit(2)
        .session(&mut *session)
        .await?;
    let Some(row) = rows.next(&mut *session).await.transpose()? else {
        return Ok(());
    };
    let another = rows.next(&mut *session).await.transpose()?.is_some();
    if !retired_credential_revocation_matches(
        another,
        row.qualifies_retirement(retired.sandbox, retired.owner, provider_key),
        &row.provider_key_id,
        retired.key,
        retired.generation,
    ) {
        return Err(RetiredCredentialError::Custody);
    }
    let deleted = revocations
        .delete_one(doc! {
            "_id": &id, "owner": retired.owner.as_str(), "sandbox_id": sandbox,
            "provider_key_id": retired.key,
        })
        .session(&mut *session)
        .await?;
    acknowledged(deleted.deleted_count)
}

// formal: core — Require exactly one acknowledged removal. | retired_credentials::rules::retired_credential_delete_applied
fn acknowledged(deleted_rows: u64) -> Result<(), RetiredCredentialError> {
    if retired_credential_delete_applied(deleted_rows) {
        Ok(())
    } else {
        Err(RetiredCredentialError::Superseded)
    }
}
