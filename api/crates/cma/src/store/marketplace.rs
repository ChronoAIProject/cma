//! MongoDB implementation of the trusted profile marketplace port.

use cma_platform::profiles::mongo_marketplace::{
    ForkInsert, MarketplaceWriteBackend, MongoMarketplace,
};
use layer2_core::ids::SubjectId;
use layer2_core::profiles::store::{ProfileStoreError, ProfileUseRecorder};
use layer2_core::profiles::{
    ForkedProfile, MarketplaceEntry, MarketplaceError, MarketplaceLocator, MarketplacePage,
    MarketplaceQuery, MarketplaceStore, ProfileCapacityBounds, ProfileVisibility,
};

use super::profile_draft_admission::{self, Error, Mutation, Pin, Pins};
use super::sandbox_mongo::MongoProfileStore;
use super::{agent_profiles, sandbox_profiles, workspace_profiles};

#[async_trait::async_trait]
impl MarketplaceWriteBackend for MongoProfileStore {
    fn encode_fork(
        &self,
        fork: &ForkedProfile,
    ) -> Result<mongodb::bson::Document, ProfileStoreError> {
        match fork {
            ForkedProfile::Agent(profile) => agent_profiles::document(profile),
            ForkedProfile::Workspace(profile) => workspace_profiles::document(profile),
            ForkedProfile::Sandbox(profile) => sandbox_profiles::document(profile),
        }
    }

    async fn insert_fork(&self, write: ForkInsert<'_>) -> Result<(), MarketplaceError> {
        use layer2_core::profiles::MarketplaceKind;

        let (pin, aggregates, revisions) = match write.source_kind {
            MarketplaceKind::Agent => (
                Pin::agent(write.source_id, write.source_revision),
                "agent_profiles",
                "agent_profile_revisions",
            ),
            MarketplaceKind::Workspace => (
                Pin::workspace(write.source_id, write.source_revision),
                "workspace_profiles",
                "workspace_profile_revisions",
            ),
            MarketplaceKind::Sandbox => (
                Pin::sandbox(write.source_id, write.source_revision),
                "sandbox_profiles",
                "sandbox_profile_revisions",
            ),
        };
        let mut pins = Pins::strict(pin);
        pins.guard(aggregates, write.aggregate_guard);
        pins.guard(revisions, write.revision_guard);
        let database = self.client.database(&write.collection.namespace().db);
        profile_draft_admission::transact(
            &self.client,
            &database,
            &mut pins,
            &Mutation::Insert {
                collection: write.collection.clone(),
                document: write.document,
            },
        )
        .await
        .map(|_| ())
        .map_err(|error| match error {
            Error::ReferenceUnavailable => MarketplaceError::NotFound,
            Error::Driver(error) => MarketplaceError::Unavailable(error.to_string()),
        })
    }
}

#[async_trait::async_trait]
impl MarketplaceStore for MongoProfileStore {
    async fn list_marketplace(
        &self,
        query: &MarketplaceQuery,
    ) -> Result<MarketplacePage, MarketplaceError> {
        MongoMarketplace::new(self).list_marketplace(query).await
    }

    async fn read_marketplace(
        &self,
        locator: &MarketplaceLocator,
    ) -> Result<MarketplaceEntry, MarketplaceError> {
        MongoMarketplace::new(self).read_marketplace(locator).await
    }

    async fn set_profile_visibility(
        &self,
        owner: &SubjectId,
        locator: &MarketplaceLocator,
        visibility: ProfileVisibility,
        updated_at: String,
        bounds: ProfileCapacityBounds,
        scanner: &dyn layer2_core::profiles::PublicValueScanner,
    ) -> Result<(), MarketplaceError> {
        MongoMarketplace::new(self)
            .set_profile_visibility(owner, locator, visibility, updated_at, bounds, scanner)
            .await
    }

    async fn fork_profile(
        &self,
        owner: &SubjectId,
        locator: &MarketplaceLocator,
        revision: u32,
        now: String,
    ) -> Result<ForkedProfile, MarketplaceError> {
        MongoMarketplace::new(self)
            .fork_profile(owner, locator, revision, now)
            .await
    }
}

#[async_trait::async_trait]
impl ProfileUseRecorder for MongoProfileStore {
    async fn record_profile_use(
        &self,
        locator: &MarketplaceLocator,
    ) -> Result<(), ProfileStoreError> {
        MongoMarketplace::new(self)
            .record_profile_use(locator)
            .await
    }
}
