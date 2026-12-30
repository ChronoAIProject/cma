//! Profile draft persistence and missed-write readback.

use crate::rules::{profile_publication_miss, retirement_write_matched};

use super::{document_encoding::ProfileDocumentInput, draft_mutation, store::ProfileStoreError};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use serde::Serialize;

// formal: core — Write the verified draft CAS and use the exact one-match success condition. | rules::retirement_write_matched
pub async fn save_draft<T: Serialize>(
    collection: &Collection<Document>,
    expected: u64,
    input: ProfileDocumentInput<'_, T>,
    schema_version: i64,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<(), ProfileStoreError> {
    let (filter, update) = draft_mutation::draft_mutation(expected, &input, schema_version)?;
    let result = collection
        .update_one(filter, update)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    if retirement_write_matched(result.matched_count) {
        return Ok(());
    }
    Err(classify_profile_miss(collection, input.id, require_version).await?)
}

// formal: core — Read MongoDB for the schema-checked miss disposition. | rules::profile_publication_miss
pub async fn classify_profile_miss(
    collection: &Collection<Document>,
    id: &str,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<ProfileStoreError, ProfileStoreError> {
    let row = collection
        .find_one(doc! { "_id": id })
        .projection(doc! { "document_schema_version": 1 })
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    classify_draft_readback(row, require_version)
}

// formal: core — Validate the returned BSON schema and use the verified present-or-absent refusal. | rules::profile_publication_miss
pub fn classify_draft_readback(
    row: Option<Document>,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<ProfileStoreError, ProfileStoreError> {
    if let Some(document) = &row {
        require_version(document).map_err(ProfileStoreError::Corrupt)?;
    }
    Ok(profile_publication_miss(
        row.is_some(),
        ProfileStoreError::Conflict,
        ProfileStoreError::NotFound,
    ))
}
