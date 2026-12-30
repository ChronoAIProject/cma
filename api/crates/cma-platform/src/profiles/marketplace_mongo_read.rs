//! Bind Marketplace reads to the six Platform Profile collections.

use super::{mongo_marketplace::MarketplaceCollections, mongo_store::MongoProfileCollections};

// formal: no decision — Borrow each pair of aggregate and revision collection handles.
pub fn marketplace_collections(store: &MongoProfileCollections) -> MarketplaceCollections<'_> {
    MarketplaceCollections {
        agent: [&store.agent_profiles, &store.agent_revisions],
        workspace: [&store.workspace_profiles, &store.workspace_revisions],
        sandbox: [&store.sandbox_profiles, &store.sandbox_revisions],
    }
}
