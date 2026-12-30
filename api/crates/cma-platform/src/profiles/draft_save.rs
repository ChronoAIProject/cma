//! Profile draft persistence and missed-write readback.

use crate::rules::{profile_publication_miss, retirement_write_matched};

use super::{document_encoding::ProfileDocumentInput, draft_mutation, store::ProfileStoreError};
use async_trait::async_trait;
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use serde::Serialize;

#[async_trait]
pub trait DraftSavePort: Send {
    async fn update(&mut self, filter: Document, update: Document) -> mongodb::error::Result<u64>;
    async fn read(&mut self, id: &str) -> mongodb::error::Result<Option<Document>>;
}

struct MongoDraftSave<'a>(&'a Collection<Document>);

#[async_trait]
impl DraftSavePort for MongoDraftSave<'_> {
    // formal: no decision — Forward the BSON mutation and project the MongoDB matched count.
    async fn update(&mut self, filter: Document, update: Document) -> mongodb::error::Result<u64> {
        self.0
            .update_one(filter, update)
            .await
            .map(|write| write.matched_count)
    }

    // formal: no decision — Read the exact identity and project its schema version.
    async fn read(&mut self, id: &str) -> mongodb::error::Result<Option<Document>> {
        self.0
            .find_one(doc! { "_id": id })
            .projection(doc! { "document_schema_version": 1 })
            .await
    }
}

// formal: core — Bind the caller's MongoDB collection to the verified draft save. | rules::retirement_write_matched
pub async fn save_draft<T: Serialize>(
    collection: &Collection<Document>,
    expected: u64,
    input: ProfileDocumentInput<'_, T>,
    schema_version: i64,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<(), ProfileStoreError> {
    execute_draft_save(
        &mut MongoDraftSave(collection),
        expected,
        input,
        schema_version,
        require_version,
    )
    .await
}

// formal: core — Prepare the draft CAS before the write and use the exact one-match success condition. | rules::retirement_write_matched
pub async fn execute_draft_save<T: Serialize>(
    port: &mut impl DraftSavePort,
    expected: u64,
    input: ProfileDocumentInput<'_, T>,
    schema_version: i64,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<(), ProfileStoreError> {
    let (filter, update) = draft_mutation::draft_mutation(expected, &input, schema_version)?;
    let matched = port
        .update(filter, update)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    if retirement_write_matched(matched) {
        return Ok(());
    }
    Err(read_draft_miss(port, input.id, require_version).await?)
}

// formal: core — Read MongoDB for the schema-checked miss disposition. | rules::profile_publication_miss
pub async fn classify_profile_miss(
    collection: &Collection<Document>,
    id: &str,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<ProfileStoreError, ProfileStoreError> {
    read_draft_miss(&mut MongoDraftSave(collection), id, require_version).await
}

// formal: core — Forward lookup failure or classify the returned schema evidence. | rules::profile_publication_miss
async fn read_draft_miss(
    port: &mut impl DraftSavePort,
    id: &str,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<ProfileStoreError, ProfileStoreError> {
    let row = port
        .read(id)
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
