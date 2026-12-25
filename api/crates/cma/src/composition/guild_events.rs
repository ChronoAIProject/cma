//! Guild's own events: the route that takes them in.
use crate::{config::Config, guild::GuildEventIntake, store::MongoStores};
use axum::Router;
use std::sync::Arc;

/// Empty with the switch off: the path then answers as any unknown one,
/// and nothing is read or written.
pub(super) fn router(config: &Config, stores: &MongoStores) -> Router {
    let Some(runtime) = &config.guild.runtime else {
        return Router::new();
    };
    let intake = GuildEventIntake::new(
        crate::config::guild_runtime::signing_keys,
        runtime.runtime_id.clone(),
        Arc::new(stores.sandbox_model.guild_work_events()),
    );
    layer1_public::rest::signed_deliveries::guild_events_router(Arc::new(intake))
}
