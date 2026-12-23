use crate::{config::Config, store::MongoStores};
use axum::Router;
use layer2_core::{
    account_deletion::AccountStanding,
    guild_shares::{GuildShareService, StoredAgents},
};
use std::sync::Arc;

/// The routes are always mounted. With the switch off the service admits no
/// new share, while reading and cancelling existing ones stay available.
pub(super) fn router(
    config: &Config,
    stores: &MongoStores,
    standing: Arc<dyn AccountStanding>,
) -> Router {
    layer1_public::rest::guild_shares_router(Arc::new(GuildShareService::new(
        Arc::new(stores.sandbox_model.guild_shares()),
        Arc::new(StoredAgents(stores.sandbox_model.clone())),
        standing,
        config.features.guild_shares,
    )))
}
