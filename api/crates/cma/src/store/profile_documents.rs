//! Shared BSON encoding and draft CAS updates for profile aggregates.

use layer2_core::profiles::store::ProfileStoreError;
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::sandbox_mongo::{
    read_record, record_bson, require_version, signed, DOCUMENT_SCHEMA_VERSION,
};

#[path = "profile_retained_reader.rs"]
mod retained_reader;

use cma_platform::profiles::document_encoding as encoding;
#[path = "profile_documents/draft_mutation.rs"]
mod mutation;

pub(in crate::store) use encoding::revision_key;
pub(super) use encoding::ProfileDocumentInput;

pub(super) fn profile_document<T: Serialize>(
    input: &ProfileDocumentInput<'_, T>,
) -> Result<Document, ProfileStoreError> {
    encoding::profile_document(input, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn revision_document<T: Serialize>(
    profile_id: &str,
    revision: u32,
    record: &T,
) -> Result<Document, ProfileStoreError> {
    encoding::revision_document(profile_id, revision, record, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn decode_record<T: DeserializeOwned>(
    document: &Document,
) -> Result<T, ProfileStoreError> {
    let hydrated = retained_reader::hydrate(document)?;
    read_record(hydrated.as_ref().unwrap_or(document)).map_err(ProfileStoreError::Corrupt)
}

pub(super) fn is_retained_profile(document: &Document) -> Result<bool, ProfileStoreError> {
    retained_reader::is_retained(document)
}

pub(super) async fn save_draft<T: Serialize>(
    collection: &Collection<Document>,
    expected: u64,
    input: ProfileDocumentInput<'_, T>,
) -> Result<(), ProfileStoreError> {
    let (filter, update) = draft_mutation(expected, &input)?;
    let result = collection
        .update_one(filter, update)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    if result.matched_count == 1 {
        return Ok(());
    }
    Err(classify_profile_miss(collection, input.id).await?)
}

pub(super) fn draft_mutation<T: Serialize>(
    expected: u64,
    input: &ProfileDocumentInput<'_, T>,
) -> Result<(Document, Document), ProfileStoreError> {
    mutation::draft_mutation(expected, input, DOCUMENT_SCHEMA_VERSION)
}

async fn classify_profile_miss(
    collection: &Collection<Document>,
    id: &str,
) -> Result<ProfileStoreError, ProfileStoreError> {
    match collection
        .find_one(doc! { "_id": id })
        .projection(doc! { "document_schema_version": 1 })
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
    {
        None => Ok(ProfileStoreError::NotFound),
        Some(document) => {
            require_version(&document).map_err(ProfileStoreError::Corrupt)?;
            Ok(ProfileStoreError::Conflict)
        }
    }
}

#[cfg(test)]
#[path = "profile_retained_reader_tests.rs"]
mod retained_reader_tests;
