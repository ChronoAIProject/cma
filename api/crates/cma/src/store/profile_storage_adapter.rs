//! Bind Platform profile storage to CMA's schema and guarded transactions.

use cma_platform::profiles::{
    default_profiles::{
        DefaultProfileBackend, DefaultProfileBootstrap, DefaultProfileKind, DefaultProfileSpec,
    },
    mongo_documents::MongoProfileDocuments,
    mongo_operator::MongoProfileAdmin,
    mongo_profiles,
    operator_inventory::InventorySource,
    publication_write::{self, PublicationSchema},
    retirement, ProfileAdminQuery, ProfileAdminStore, ProfileAdminSummary, ProfileCapacityBounds,
    ProfileLocator, ProfilePage, ProfileStoreError, PublicValueScanner,
};
use futures_util::future::BoxFuture;
use layer2_core::{ids::SubjectId, StoreError};
use mongodb::{
    bson::{Bson, Document},
    ClientSession, Collection,
};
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
        SCHEMA.decode_record(document, read_record, |row| {
            crate::store::profile_retained_reader::hydrate(row, require_version)
        })
    }

    pub(in crate::store) fn is_retained_profile(
        document: &Document,
    ) -> Result<bool, ProfileStoreError> {
        crate::store::profile_retained_reader::is_retained(document, require_version)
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

pub(super) mod references {
    use super::*;
    use crate::store::{
        agent_profiles, profile_pin_admission, sandbox_profiles, workspace_profiles,
    };
    use cma_platform::profiles::{
        mongo_references::{self, PublicationPins, PublicationReferences},
        publication_write::PublishError,
        SandboxProfile, WorkspaceProfile,
    };
    use mongodb::Database;

    struct Pins;

    #[async_trait::async_trait]
    impl PublicationPins for Pins {
        async fn agent(
            &self,
            database: &Database,
            id: &str,
            revision: u32,
            digest: &str,
            session: &mut ClientSession,
        ) -> mongodb::error::Result<bool> {
            profile_pin_admission::agent(database, id, revision, Some(digest), session).await
        }

        async fn workspace(
            &self,
            database: &Database,
            id: &str,
            revision: u32,
            digest: &str,
            session: &mut ClientSession,
        ) -> mongodb::error::Result<bool> {
            profile_pin_admission::workspace(database, id, revision, Some(digest), session).await
        }
    }

    fn sources<'a>(
        store: &'a MongoProfileStore,
        parent: &Collection<Document>,
    ) -> PublicationReferences<'a> {
        PublicationReferences {
            agent_profiles: &store.agent_profiles,
            agent_revisions: &store.agent_revisions,
            workspace_profiles: &store.workspace_profiles,
            workspace_revisions: &store.workspace_revisions,
            sandbox_revisions: &store.sandbox_revisions,
            database: store.client.database(&parent.namespace().db),
            read_agent: agent_profiles::read_profile,
            read_agent_revision: agent_profiles::read_revision,
            read_workspace: workspace_profiles::read_profile,
            read_workspace_revision: workspace_profiles::read_revision,
            read_sandbox_revision: sandbox_profiles::read_revision,
        }
    }

    pub(in crate::store) async fn workspace_references(
        store: &MongoProfileStore,
        parent: &WorkspaceProfile,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        mongo_references::workspace_references(
            &sources(store, &store.workspace_profiles),
            &Pins,
            parent,
            session,
        )
        .await
    }

    pub(in crate::store) async fn sandbox_references(
        store: &MongoProfileStore,
        parent: &SandboxProfile,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        mongo_references::sandbox_references(
            &sources(store, &store.sandbox_profiles),
            &Pins,
            parent,
            session,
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

#[async_trait::async_trait]
impl DefaultProfileBackend for MongoProfileStore {
    async fn insert_seed(
        &self,
        collection: &Collection<Document>,
        filter: Document,
        update: Document,
    ) -> mongodb::error::Result<()> {
        let database = self.client.database(&collection.namespace().db);
        cma_service_migrations::update(&database, collection.name(), filter, update, true, false)
            .await
    }

    fn require_version(&self, document: &Document) -> Result<(), String> {
        require_version(document)
    }

    fn read_record<T: DeserializeOwned>(&self, document: &Document) -> Result<T, String> {
        read_record(document)
    }

    fn log_held_document(&self, collection: &str, id: Option<&Bson>) {
        super::schema::log_held_document(collection, id);
    }

    fn replace_held_profiles(&self, held: Vec<String>) {
        *self
            .held_default_profiles
            .write()
            .expect("default Profile holds") = held;
    }
}

impl MongoProfileStore {
    fn default_profile_bootstrap(&self) -> DefaultProfileBootstrap<'_, Self> {
        use super::{agent_profiles, sandbox_profiles, workspace_profiles};

        DefaultProfileBootstrap {
            backend: self,
            agent: DefaultProfileKind {
                profiles: &self.agent_profiles,
                revisions: &self.agent_revisions,
                encode_profile: agent_profiles::document,
                read_profile: agent_profiles::read_profile,
                read_revision: agent_profiles::read_revision,
            },
            workspace: DefaultProfileKind {
                profiles: &self.workspace_profiles,
                revisions: &self.workspace_revisions,
                encode_profile: workspace_profiles::document,
                read_profile: workspace_profiles::read_profile,
                read_revision: workspace_profiles::read_revision,
            },
            sandbox: DefaultProfileKind {
                profiles: &self.sandbox_profiles,
                revisions: &self.sandbox_revisions,
                encode_profile: sandbox_profiles::document,
                read_profile: sandbox_profiles::read_profile,
                read_revision: sandbox_profiles::read_revision,
            },
            schema_version: DOCUMENT_SCHEMA_VERSION,
            baseline_services: crate::config::REQUIRED_BASELINE_SERVICES,
            contain_documents: self.startup_document_containment,
        }
    }

    pub(crate) async fn seed_default_profiles(
        &self,
        spec: &DefaultProfileSpec,
        bounds: ProfileCapacityBounds,
        scanner: &dyn PublicValueScanner,
    ) -> Result<(), StoreError> {
        self.default_profile_bootstrap()
            .seed_default_profiles(spec, bounds, scanner)
            .await
    }

    pub(crate) async fn verify_seeded_profiles(
        &self,
        spec: &DefaultProfileSpec,
        bounds: ProfileCapacityBounds,
        scanner: &dyn PublicValueScanner,
    ) -> Result<(), StoreError> {
        self.default_profile_bootstrap()
            .verify_seeded_profiles(spec, bounds, scanner)
            .await
    }
}

#[cfg(test)]
#[path = "profile_retained_reader_tests.rs"]
mod retained_reader_tests;
