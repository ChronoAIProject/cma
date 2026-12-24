use crate::{config::Config, store::MongoStores};
use axum::Router;
use layer2_core::{
    account_deletion::AccountStanding,
    guild_shares::{
        launch::{GuildLaunchCommandAuthorizer, GuildLaunchGrantService, GuildLaunchService},
        GuildShareService, StoredAgents,
    },
    sandbox::agent_io::{AgentCommandAuthorizer, AgentCommandService},
};
use std::sync::Arc;

fn shares(
    config: &Config,
    stores: &MongoStores,
    standing: Arc<dyn AccountStanding>,
) -> Arc<GuildShareService> {
    Arc::new(GuildShareService::new(
        Arc::new(stores.sandbox_model.guild_shares()),
        Arc::new(StoredAgents(stores.sandbox_model.clone())),
        standing,
        config.features.guild_shares,
    ))
}

/// Judges queued commands before they run. One admitted under a launch grant
/// is judged by that grant's records; every other command goes to `others`
/// exactly as before. Nothing here admits a launch: no interface does yet,
/// and configuration refuses to enable launches, so no such command exists.
pub(super) fn command_authorizer(
    config: &Config,
    stores: &MongoStores,
    standing: Arc<dyn AccountStanding>,
    commands: Arc<AgentCommandService>,
    others: Arc<dyn AgentCommandAuthorizer>,
) -> Arc<dyn AgentCommandAuthorizer> {
    let launches = Arc::new(GuildLaunchService::new(
        shares(config, stores, standing.clone()),
        Arc::new(stores.sandbox_model.guild_launch_grants()),
        Arc::new(stores.sandbox_model.guild_launch_uses()),
        standing,
        commands,
        stores.sandbox_model.clone(),
        config.guild_launch,
    ));
    Arc::new(GuildLaunchCommandAuthorizer::new(launches, others))
}

/// The routes are always mounted. With the switch off the service admits no
/// new share, while reading and cancelling existing ones stay available. No
/// launch grant can be given: configuration refuses to enable launches.
pub(super) fn router(
    config: &Config,
    stores: &MongoStores,
    standing: Arc<dyn AccountStanding>,
) -> Router {
    let shares = shares(config, stores, standing.clone());
    let grants = Arc::new(GuildLaunchGrantService::new(
        shares.clone(),
        Arc::new(stores.sandbox_model.guild_launch_grants()),
        Arc::new(stores.sandbox_model.guild_launch_uses()),
        standing,
        config.guild_launch,
    ));
    layer1_public::rest::guild_shares_router(shares, grants)
}
