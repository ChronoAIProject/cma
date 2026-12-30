//! Bind Platform marketplace reads to CMA collections, codecs and directory.

use std::{collections::BTreeMap, sync::RwLock};

use cma_platform::profiles::{
    marketplace_support::{
        self, MarketplaceCollections, MarketplaceReadBackend, PublicationMetadata,
    },
    AgentProfile, AgentProfileRevision, MarketplaceError, MarketplaceKind, ProfileStoreError,
    SandboxProfile, SandboxProfileRevision, WorkspaceProfile, WorkspaceProfileRevision,
};
use layer2_core::StoreError;
use mongodb::bson::Document;

use super::{
    agent_profiles, directory,
    sandbox_mongo::{require_version, MongoProfileStore, DOCUMENT_SCHEMA_VERSION},
    sandbox_profiles, workspace_profiles,
};

pub(super) use cma_platform::profiles::marketplace_support::{
    collections_for_locator, driver_error, find_public_profile, fork_name, store_error,
    ProfileCollections, StoredProfile, StoredRevision, SYSTEM_OWNER,
};

#[async_trait::async_trait]
impl MarketplaceReadBackend for MongoProfileStore {
    const SCHEMA_VERSION: i64 = DOCUMENT_SCHEMA_VERSION;

    fn collections(&self) -> MarketplaceCollections<'_> {
        MarketplaceCollections {
            agent: [&self.agent_profiles, &self.agent_revisions],
            workspace: [&self.workspace_profiles, &self.workspace_revisions],
            sandbox: [&self.sandbox_profiles, &self.sandbox_revisions],
        }
    }

    fn held_default_profiles(&self) -> &RwLock<Vec<String>> {
        &self.held_default_profiles
    }

    fn require_version(document: &Document) -> Result<(), String> {
        require_version(document)
    }

    fn read_agent(document: &Document) -> Result<AgentProfile, ProfileStoreError> {
        agent_profiles::read_profile(document)
    }

    fn read_workspace(document: &Document) -> Result<WorkspaceProfile, ProfileStoreError> {
        workspace_profiles::read_profile(document)
    }

    fn read_sandbox(document: &Document) -> Result<SandboxProfile, ProfileStoreError> {
        sandbox_profiles::read_profile(document)
    }

    fn read_agent_revision(document: &Document) -> Result<AgentProfileRevision, ProfileStoreError> {
        agent_profiles::read_revision(document)
    }

    fn read_workspace_revision(
        document: &Document,
    ) -> Result<WorkspaceProfileRevision, ProfileStoreError> {
        workspace_profiles::read_revision(document)
    }

    fn read_sandbox_revision(
        document: &Document,
    ) -> Result<SandboxProfileRevision, ProfileStoreError> {
        sandbox_profiles::read_revision(document)
    }

    async fn public_display_names(
        &self,
        database: &str,
        subjects: &[String],
    ) -> Result<BTreeMap<String, String>, StoreError> {
        directory::public_display_names(&self.client, database, subjects).await
    }
}

pub(super) fn decode_profile(
    kind: MarketplaceKind,
    document: &Document,
) -> Result<StoredProfile, MarketplaceError> {
    marketplace_support::decode_profile::<MongoProfileStore>(kind, document)
}

pub(super) fn decode_revision(
    kind: MarketplaceKind,
    document: &Document,
) -> Result<StoredRevision, MarketplaceError> {
    marketplace_support::decode_revision::<MongoProfileStore>(kind, document)
}

pub(super) fn publication_metadata(
    document: &Document,
) -> Result<PublicationMetadata, MarketplaceError> {
    marketplace_support::publication_metadata::<MongoProfileStore>(document)
}

pub(super) async fn find_revision(
    target: ProfileCollections<'_>,
    id: &str,
    revision: u32,
) -> Result<StoredRevision, MarketplaceError> {
    marketplace_support::find_revision::<MongoProfileStore>(target, id, revision).await
}
