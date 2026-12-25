//! Telling Guild workspaces of the shares made with them: the client that
//! calls Guild as this service's own account, and the rounds that keep
//! each workspace told.
use crate::{
    config::{guild_service, Config},
    guild::GuildAgentDirectory,
    producer_token::{oauth::ClientCredentialsProvider, TokenAsk},
    store::MongoStores,
};
use cma_am_auth::auth::AuthState;
use layer2_core::guild_shares::work::{GuildRegistrar, StoredTitles};
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle};

/// Time between two rounds of one replica.
const ROUND_PAUSE: Duration = Duration::from_secs(5);

/// The rounds that list shares with their workspaces and take them back.
/// Every replica runs them. A record is worked on by the replica that
/// claimed it, so replicas do not need to take turns.
pub(crate) struct GuildRegistrationWorker(GuildRegistrar);

impl GuildRegistrationWorker {
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            self.0
                .run(ROUND_PAUSE, crate::shutdown::signalled(shutdown))
                .await;
        })
    }
}

/// Composed only with the Guild runtime switched on. Off, nothing calls
/// Guild and nothing reads what it was told.
///
/// The token comes from the identity source this service signs people in
/// with, asked as the service account configured for Guild. A deployment
/// without such a source has nobody to ask, and does not start with the
/// switch on.
pub(super) fn compose(
    config: &Config,
    stores: &MongoStores,
    auth: &AuthState,
) -> Result<Option<GuildRegistrationWorker>, String> {
    let Some(runtime) = &config.guild.runtime else {
        return Ok(None);
    };
    let service = &runtime.service;
    let origin = auth
        .identity_origin()
        .and_then(|origin| reqwest::Url::parse(origin).ok())
        .ok_or("CHRONO_GUILD_RUNTIME_ENABLED requires an identity source to sign in to")?;
    let secret = guild_service::client_secret()
        .ok_or("CHRONO_GUILD_RUNTIME_ENABLED requires CHRONO_GUILD_CLIENT_SECRET")?;
    let ask = TokenAsk {
        scope: service.token_scope.clone(),
        audience: service.token_audience.clone(),
        user_agent: "CMA-Guild/1",
        logged_as: "Guild service token refresh",
    };
    let tokens = ClientCredentialsProvider::asking(
        &origin,
        service.client_id.clone(),
        secret.as_str().to_owned(),
        ask,
    )?;
    let directory =
        GuildAgentDirectory::new(service.url.clone(), runtime.runtime_id.clone(), tokens)?;
    let model = &stores.sandbox_model;
    let ending = Arc::new(model.guild_launch_ending());
    Ok(Some(GuildRegistrationWorker(GuildRegistrar::new(
        Arc::new(model.guild_shares()),
        Arc::new(model.guild_launch_grants()),
        ending.clone(),
        ending,
        Arc::new(StoredTitles(model.clone())),
        Arc::new(model.guild_registrations()),
        Arc::new(directory),
    ))))
}
