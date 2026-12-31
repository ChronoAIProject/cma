//! MongoDB implementation of the trusted profile marketplace port.

use super::{
    ForkedProfile, MarketplaceEntry, MarketplaceError, MarketplaceLocator, MarketplacePage,
    MarketplaceQuery, MarketplaceStore, ProfileCapacityBounds, ProfileStoreError,
    ProfileUseRecorder, ProfileVisibility, PublicValueScanner,
};
use cma_types::SubjectId;

pub use super::marketplace_mutations::{
    marketplace_fork_guards, marketplace_use_counter_write, ForkInsert, MarketplaceWriteBackend,
};
pub use super::marketplace_query::marketplace_list_filter;
pub use super::marketplace_support::{MarketplaceCollections, MarketplaceReadBackend};

/// Use the backend's collection, codec and transaction bindings for Marketplace operations.
pub struct MongoMarketplace<'a, B> {
    backend: &'a B,
}

impl<'a, B> MongoMarketplace<'a, B> {
    pub fn new(backend: &'a B) -> Self {
        Self { backend }
    }
}

#[async_trait::async_trait]
impl<B: MarketplaceWriteBackend> MarketplaceStore for MongoMarketplace<'_, B> {
    async fn list_marketplace(
        &self,
        query: &MarketplaceQuery,
    ) -> Result<MarketplacePage, MarketplaceError> {
        super::marketplace_query::list_marketplace(self.backend, query).await
    }

    async fn read_marketplace(
        &self,
        locator: &MarketplaceLocator,
    ) -> Result<MarketplaceEntry, MarketplaceError> {
        super::marketplace_query::read_marketplace(self.backend, locator).await
    }

    async fn set_profile_visibility(
        &self,
        owner: &SubjectId,
        locator: &MarketplaceLocator,
        visibility: ProfileVisibility,
        updated_at: String,
        bounds: ProfileCapacityBounds,
        scanner: &dyn PublicValueScanner,
    ) -> Result<(), MarketplaceError> {
        super::marketplace_visibility::set_profile_visibility(
            self.backend,
            owner,
            locator,
            visibility,
            updated_at,
            bounds,
            scanner,
        )
        .await
    }

    // formal: core — Delegate the same requester, locator, immutable revision and time to the fork path. | rules::marketplace_fork_dispatch
    async fn fork_profile(
        &self,
        owner: &SubjectId,
        locator: &MarketplaceLocator,
        revision: u32,
        now: String,
    ) -> Result<ForkedProfile, MarketplaceError> {
        super::marketplace_mutations::fork_profile(self.backend, owner, locator, revision, now)
            .await
    }
}

#[async_trait::async_trait]
impl<B: MarketplaceWriteBackend> ProfileUseRecorder for MongoMarketplace<'_, B> {
    // formal: core — Use the delegated exact one-match decision on the original Profile locator. | rules::retirement_write_matched
    async fn record_profile_use(
        &self,
        locator: &MarketplaceLocator,
    ) -> Result<(), ProfileStoreError> {
        super::marketplace_mutations::record_profile_use(self.backend, locator).await
    }
}
