//! Remove the stored rows of one retired provider key.

use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection};

use super::identity::{
    credential_id, retirement_material_projection, revocation_id, ProviderKeyCheck,
    RetirementMaterial, RevocationDocument,
};
use super::rules::{
    retired_credential_delete_applied, retired_credential_lookup,
    retired_credential_material_matches, retired_credential_revocation_matches,
    RetiredCredentialLookup,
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
    let mut rows = materials
        .find(stored_credential_query(retired))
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

// formal: core — Look for the exact key and, when a generation is sealed, for the row of that generation. | retired_credentials::rules::retired_credential_lookup
pub fn stored_credential_query(retired: &RetiredKey<'_>) -> Document {
    let lookup = retired_credential_lookup(
        retired.sandbox.as_str(),
        retired.key,
        retired.sealed_generation,
    );
    match lookup {
        RetiredCredentialLookup::Key { sandbox, key } => {
            doc! {"sandbox_id": sandbox, "provider_key_id": key}
        }
        RetiredCredentialLookup::KeyOrGeneration {
            sandbox,
            key,
            generation,
        } => doc! {"$or": [
            {"sandbox_id": sandbox, "provider_key_id": key},
            {"_id": credential_id(retired.sandbox, generation)},
        ]},
    }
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
pub(super) fn acknowledged(deleted_rows: u64) -> Result<(), RetiredCredentialError> {
    if retired_credential_delete_applied(deleted_rows) {
        Ok(())
    } else {
        Err(RetiredCredentialError::Superseded)
    }
}
