//! Profile draft persistence and missed-write readback.

use super::{ProfileDocumentInput, ProfileStoreError};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use serde::Serialize;

pub(in crate::store) async fn save_draft<T: Serialize>(
    collection: &Collection<Document>,
    expected: u64,
    input: ProfileDocumentInput<'_, T>,
    schema_version: i64,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<(), ProfileStoreError> {
    let (filter, update) = super::mutation::draft_mutation(expected, &input, schema_version)?;
    let result = collection
        .update_one(filter, update)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    if result.matched_count == 1 {
        return Ok(());
    }
    Err(classify_profile_miss(collection, input.id, require_version).await?)
}

pub(in crate::store) async fn classify_profile_miss(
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

pub(in crate::store) fn classify_draft_readback(
    row: Option<Document>,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<ProfileStoreError, ProfileStoreError> {
    match row {
        None => Ok(ProfileStoreError::NotFound),
        Some(document) => {
            require_version(&document).map_err(ProfileStoreError::Corrupt)?;
            Ok(ProfileStoreError::Conflict)
        }
    }
}

#[cfg(test)]
#[path = "draft_save_tests.rs"]
mod draft_save_tests;
