use super::*;
use crate::store::sandbox_credentials::retirement_identity::{
    retirement_material_projection, RetirementMaterial,
};

pub(super) async fn delete_retired_key(
    session: &mut ClientSession,
    database: &Database,
    sandbox: &Sandbox,
    key: &str,
    generation: Option<u64>,
    sealed_generation: Option<u64>,
    connection_ref: Option<&str>,
) -> Result<(), WriterError> {
    let material = database.collection::<RetirementMaterial>(SANDBOX_CREDENTIALS);
    let identity = doc! {"sandbox_id": sandbox.id.as_str(), "provider_key_id": key};
    let mut query = identity.clone();
    if let Some(generation) = sealed_generation {
        query =
            doc! {"$or": [identity.clone(), doc! {"_id": credential_id(&sandbox.id, generation)}]};
    }
    let mut rows = material
        .find(query)
        .projection(retirement_material_projection())
        .limit(2)
        .session(&mut *session)
        .await?;
    if let Some(row) = rows.next(&mut *session).await.transpose()? {
        let current_generation = row.qualify(&sandbox.id, &sandbox.owner)?;
        if rows.next(&mut *session).await.transpose()?.is_some()
            || row.provider_key_id != key
            || generation != Some(current_generation)
            || connection_ref.is_some_and(|expected| {
                row.github_route
                    .as_ref()
                    .map(|route| route.service_id.as_str())
                    != Some(expected)
            })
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
            || !row.qualifies_retirement(&sandbox.id, &sandbox.owner)
            || row.provider_key_id != key
            || generation.is_none()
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
