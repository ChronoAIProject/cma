//! Shared BSON encoding and draft CAS updates for profile aggregates.

use layer2_core::profiles::store::ProfileStoreError;
use mongodb::bson::Document;
use mongodb::Collection;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::sandbox_mongo::{read_record, require_version, DOCUMENT_SCHEMA_VERSION};

use cma_platform::profiles::draft_save;

use cma_platform::profiles::document_encoding as encoding;
use cma_platform::profiles::draft_mutation as mutation;
use cma_platform::profiles::retained_reader;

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
    let hydrated = retained_reader::hydrate(document, require_version)?;
    read_record(hydrated.as_ref().unwrap_or(document)).map_err(ProfileStoreError::Corrupt)
}

pub(super) fn is_retained_profile(document: &Document) -> Result<bool, ProfileStoreError> {
    retained_reader::is_retained(document, require_version)
}

pub(super) async fn save_draft<T: Serialize>(
    collection: &Collection<Document>,
    expected: u64,
    input: ProfileDocumentInput<'_, T>,
) -> Result<(), ProfileStoreError> {
    draft_save::save_draft(
        collection,
        expected,
        input,
        DOCUMENT_SCHEMA_VERSION,
        require_version,
    )
    .await
}

pub(super) async fn classify_profile_miss(
    collection: &Collection<Document>,
    id: &str,
) -> Result<ProfileStoreError, ProfileStoreError> {
    draft_save::classify_profile_miss(collection, id, require_version).await
}

pub(super) fn draft_mutation<T: Serialize>(
    expected: u64,
    input: &ProfileDocumentInput<'_, T>,
) -> Result<(Document, Document), ProfileStoreError> {
    mutation::draft_mutation(expected, input, DOCUMENT_SCHEMA_VERSION)
}

#[cfg(test)]
#[path = "profile_retained_reader_tests.rs"]
mod retained_reader_tests;
