use super::*;

pub(super) async fn delete_retired_key(
    session: &mut ClientSession,
    database: &Database,
    sandbox: &Sandbox,
    key: &str,
    generation: Option<u64>,
    sealed_generation: Option<u64>,
) -> Result<(), WriterError> {
    let material = database.collection::<CredentialDocument>(SANDBOX_CREDENTIALS);
    let identity = doc! {"sandbox_id": sandbox.id.as_str(), "provider_key_id": key};
    let mut query = identity.clone();
    if let Some(generation) = sealed_generation {
        query =
            doc! {"$or": [identity.clone(), doc! {"_id": credential_id(&sandbox.id, generation)}]};
    }
    let mut rows = material.find(query).limit(2).session(&mut *session).await?;
    if let Some(row) = rows.next(&mut *session).await.transpose()? {
        let current_generation =
            u64::try_from(row.generation).map_err(|_| retirement_authority_error())?;
        if rows.next(&mut *session).await.transpose()?.is_some()
            || row.document_schema_version != DOCUMENT_SCHEMA_VERSION
            || row.owner != sandbox.owner.as_str()
            || row.sandbox_id != sandbox.id.as_str()
            || row.provider_key_id != key
            || !row.source.is_managed()
            || current_generation == 0
            || generation != Some(current_generation)
            || row.id != credential_id(&sandbox.id, current_generation)
        {
            return Err(retirement_authority_error());
        }
        if material
            .delete_one(doc! {
                "_id": row.id, "owner": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(),
                "provider_key_id": key, "generation": row.generation,
            })
            .session(&mut *session)
            .await?
            .deleted_count
            != 1
        {
            return Err(WriterError::Superseded);
        }
    }
    let revocations = database.collection::<RevocationDocument>(SANDBOX_CREDENTIAL_REVOCATIONS);
    let id = revocation_id(&sandbox.id, key);
    let mut rows = revocations
        .find(doc! {"$or": [identity, doc! {"_id": &id}]})
        .limit(2)
        .session(&mut *session)
        .await?;
    if let Some(row) = rows.next(&mut *session).await.transpose()? {
        if rows.next(&mut *session).await.transpose()?.is_some()
            || row.document_schema_version != DOCUMENT_SCHEMA_VERSION
            || row.owner != sandbox.owner.as_str()
            || row.sandbox_id != sandbox.id.as_str()
            || row.provider_key_id != key
            || generation.is_none()
            || row.id != id
        {
            return Err(retirement_authority_error());
        }
        if revocations
            .delete_one(doc! {
                "_id": &id, "owner": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(),
                "provider_key_id": key,
            })
            .session(&mut *session)
            .await?
            .deleted_count
            != 1
        {
            return Err(WriterError::Superseded);
        }
    }
    Ok(())
}
