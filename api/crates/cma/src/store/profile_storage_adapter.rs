//! Bind Platform profile storage to CMA's schema and guarded transactions.

use cma_platform::profiles::{
    mongo_documents::MongoProfileDocuments,
    mongo_operator::MongoProfileAdmin,
    mongo_profiles,
    operator_inventory::InventorySource,
    publication_write::{self, PublicationSchema},
    retirement, ProfileAdminQuery, ProfileAdminStore, ProfileAdminSummary, ProfileLocator,
    ProfilePage, ProfileStoreError,
};
use futures_util::future::BoxFuture;
use layer2_core::ids::SubjectId;
use mongodb::{bson::Document, ClientSession, Collection};
use serde::{de::DeserializeOwned, Serialize};

use super::{
    sandbox_mongo::{read_record, require_version, MongoProfileStore, DOCUMENT_SCHEMA_VERSION},
    transaction_terminal::GuardedTerminal as _,
};

pub(super) mod documents {
    use super::*;

    pub(in crate::store) use cma_platform::profiles::document_encoding::revision_key;
    pub(in crate::store) use cma_platform::profiles::document_encoding::ProfileDocumentInput;

    const SCHEMA: MongoProfileDocuments = MongoProfileDocuments {
        schema_version: DOCUMENT_SCHEMA_VERSION,
        require_version,
    };

    pub(in crate::store) fn profile_document<T: Serialize>(
        input: &ProfileDocumentInput<'_, T>,
    ) -> Result<Document, ProfileStoreError> {
        SCHEMA.profile_document(input)
    }

    pub(in crate::store) fn revision_document<T: Serialize>(
        profile_id: &str,
        revision: u32,
        record: &T,
    ) -> Result<Document, ProfileStoreError> {
        SCHEMA.revision_document(profile_id, revision, record)
    }

    pub(in crate::store) fn decode_record<T: DeserializeOwned>(
        document: &Document,
    ) -> Result<T, ProfileStoreError> {
        SCHEMA.decode_record(document, read_record)
    }

    pub(in crate::store) fn is_retained_profile(
        document: &Document,
    ) -> Result<bool, ProfileStoreError> {
        SCHEMA.is_retained_profile(document)
    }

    pub(in crate::store) async fn save_draft<T: Serialize>(
        collection: &Collection<Document>,
        expected: u64,
        input: ProfileDocumentInput<'_, T>,
    ) -> Result<(), ProfileStoreError> {
        SCHEMA.save_draft(collection, expected, input).await
    }

    pub(in crate::store) async fn classify_profile_miss(
        collection: &Collection<Document>,
        id: &str,
    ) -> Result<ProfileStoreError, ProfileStoreError> {
        SCHEMA.classify_profile_miss(collection, id).await
    }

    pub(in crate::store) fn draft_mutation<T: Serialize>(
        expected: u64,
        input: &ProfileDocumentInput<'_, T>,
    ) -> Result<(Document, Document), ProfileStoreError> {
        SCHEMA.draft_mutation(expected, input)
    }
}

pub(super) mod queries {
    use super::*;

    pub(in crate::store) use cma_platform::profiles::lookup::{get_profile, get_revision};
    pub(in crate::store) use cma_platform::profiles::page_reads::{list_profiles, list_revisions};
    pub(in crate::store) use cma_platform::profiles::publication_write::PublishError;
    pub(in crate::store) use cma_platform::profiles::retry_pause::retry_pause;

    pub(in crate::store) async fn retire_profile(
        collection: &Collection<Document>,
        id: &str,
        owner: &SubjectId,
        retired_at: String,
    ) -> Result<(), ProfileStoreError> {
        retirement::retire_profile(collection, id, owner, retired_at, DOCUMENT_SCHEMA_VERSION).await
    }

    fn abort_read(session: &mut ClientSession) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = session.abort_guarded().await;
        })
    }

    pub(in crate::store) async fn read_after_unknown_commit(
        session: &mut ClientSession,
        collection: &Collection<Document>,
        filter: Document,
    ) -> Result<Option<Document>, ProfileStoreError> {
        mongo_profiles::read_after_unknown_commit(session, collection, filter, abort_read).await
    }

    pub(in crate::store) async fn get_revision_after_unknown_commit<T: DeserializeOwned>(
        session: &mut ClientSession,
        collection: &Collection<Document>,
        profile_id: &str,
        revision: u32,
        decode: fn(&Document) -> Result<T, ProfileStoreError>,
    ) -> Result<Option<T>, ProfileStoreError> {
        mongo_profiles::get_revision_after_unknown_commit(
            session, collection, profile_id, revision, decode, abort_read,
        )
        .await
    }

    pub(in crate::store) async fn advance_publication(
        collection: &Collection<Document>,
        session: &mut ClientSession,
        id: &str,
        expected: u64,
        published_at: &str,
        initial_only: bool,
    ) -> Result<(Document, u32), PublishError> {
        publication_write::advance_publication(
            collection,
            session,
            PublicationSchema {
                version: DOCUMENT_SCHEMA_VERSION,
                require_version,
            },
            id,
            expected,
            published_at,
            initial_only,
        )
        .await
    }
}

fn decode_agent(document: &Document) -> Result<ProfileAdminSummary, ProfileStoreError> {
    super::agent_profiles::read_profile(document).map(|profile| ProfileAdminSummary::from(&profile))
}

fn decode_workspace(document: &Document) -> Result<ProfileAdminSummary, ProfileStoreError> {
    super::workspace_profiles::read_profile(document)
        .map(|profile| ProfileAdminSummary::from(&profile))
}

fn decode_sandbox(document: &Document) -> Result<ProfileAdminSummary, ProfileStoreError> {
    super::sandbox_profiles::read_profile(document)
        .map(|profile| ProfileAdminSummary::from(&profile))
}

fn operator(store: &MongoProfileStore) -> MongoProfileAdmin<'_> {
    MongoProfileAdmin {
        agent: InventorySource {
            collection: &store.agent_profiles,
            decode: decode_agent,
        },
        workspace: InventorySource {
            collection: &store.workspace_profiles,
            decode: decode_workspace,
        },
        sandbox: InventorySource {
            collection: &store.sandbox_profiles,
            decode: decode_sandbox,
        },
    }
}

#[async_trait::async_trait]
impl ProfileAdminStore for MongoProfileStore {
    async fn list_profiles(
        &self,
        query: &ProfileAdminQuery,
    ) -> Result<ProfilePage<ProfileAdminSummary>, ProfileStoreError> {
        operator(self).list_profiles(query).await
    }

    async fn retire_profile(
        &self,
        locator: &ProfileLocator,
        retired_at: String,
    ) -> Result<ProfileAdminSummary, ProfileStoreError> {
        operator(self)
            .retire_profile(
                locator,
                retired_at,
                DOCUMENT_SCHEMA_VERSION,
                require_version,
            )
            .await
    }
}

#[cfg(test)]
#[path = "profile_retained_reader_tests.rs"]
mod retained_reader_tests;
