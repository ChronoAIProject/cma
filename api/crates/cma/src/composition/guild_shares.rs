use crate::{config::Config, store::MongoStores};
use axum::Router;
use layer2_core::{
    account_deletion::AccountStanding,
    guild_shares::{launch::GuildLaunchGrantService, GuildShareService, StoredAgents},
};
use std::sync::Arc;

/// The routes are always mounted. With the switch off the service admits no
/// new share, while reading and cancelling existing ones stay available. No
/// launch grant can be given: configuration refuses to enable launches.
pub(super) fn router(
    config: &Config,
    stores: &MongoStores,
    standing: Arc<dyn AccountStanding>,
) -> Router {
    let shares = Arc::new(GuildShareService::new(
        Arc::new(stores.sandbox_model.guild_shares()),
        Arc::new(StoredAgents(stores.sandbox_model.clone())),
        standing.clone(),
        config.features.guild_shares,
    ));
    let grants = Arc::new(GuildLaunchGrantService::new(
        shares.clone(),
        Arc::new(stores.sandbox_model.guild_launch_grants()),
        standing,
        config.guild_launch,
    ));
    layer1_public::rest::guild_shares_router(shares, grants)
}
