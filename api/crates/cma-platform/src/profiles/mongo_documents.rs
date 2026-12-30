//! Shared BSON encoding and draft CAS updates for profile aggregates.

use mongodb::{bson::Document, Collection};
use serde::{de::DeserializeOwned, Serialize};

use super::{document_encoding, draft_mutation, draft_save, retained_reader, ProfileStoreError};
use document_encoding::ProfileDocumentInput;

/// The version and validation used by the owning store.
pub struct MongoProfileDocuments {
    pub schema_version: i64,
    pub require_version: fn(&Document) -> Result<(), String>,
}

impl MongoProfileDocuments {
    // formal: no decision — Forward the profile and version to the BSON codec.
    pub fn profile_document<T: Serialize>(
        &self,
        input: &ProfileDocumentInput<'_, T>,
    ) -> Result<Document, ProfileStoreError> {
        document_encoding::profile_document(input, self.schema_version)
    }

    // formal: core — Encode an immutable revision under the caller's schema version. | rules::profile_revision_lookup_key
    pub fn revision_document<T: Serialize>(
        &self,
        profile_id: &str,
        revision: u32,
        record: &T,
    ) -> Result<Document, ProfileStoreError> {
        document_encoding::revision_document(profile_id, revision, record, self.schema_version)
    }

    // formal: core — Decode the verified retained representation when present, else the original row. | rules::retained_profile_record_allowed
    pub fn decode_record<T: DeserializeOwned>(
        &self,
        document: &Document,
        read_record: fn(&Document) -> Result<T, String>,
    ) -> Result<T, ProfileStoreError> {
        let hydrated = retained_reader::hydrate(document, self.require_version)?;
        read_record(hydrated.as_ref().unwrap_or(document)).map_err(ProfileStoreError::Corrupt)
    }

    // formal: core — Forward the aggregate and its schema validator to the retained reader. | rules::retained_profile_kind
    pub fn is_retained_profile(&self, document: &Document) -> Result<bool, ProfileStoreError> {
        retained_reader::is_retained(document, self.require_version)
    }

    // formal: core — Send the validated draft update and classify a missed MongoDB write. | rules::profile_draft_write_allowed
    pub async fn save_draft<T: Serialize>(
        &self,
        collection: &Collection<Document>,
        expected: u64,
        input: ProfileDocumentInput<'_, T>,
    ) -> Result<(), ProfileStoreError> {
        draft_save::save_draft(
            collection,
            expected,
            input,
            self.schema_version,
            self.require_version,
        )
        .await
    }

    // formal: core — Preserve the stored profile refusal from the MongoDB readback. | rules::profile_publication_miss
    pub async fn classify_profile_miss(
        &self,
        collection: &Collection<Document>,
        id: &str,
    ) -> Result<ProfileStoreError, ProfileStoreError> {
        draft_save::classify_profile_miss(collection, id, self.require_version).await
    }

    // formal: core — Prepare the validated draft update for the supplied schema version. | rules::profile_draft_write_allowed
    pub fn draft_mutation<T: Serialize>(
        &self,
        expected: u64,
        input: &ProfileDocumentInput<'_, T>,
    ) -> Result<(Document, Document), ProfileStoreError> {
        draft_mutation::draft_mutation(expected, input, self.schema_version)
    }
}
