//! What works with Guild workspaces as this service's own account: the
//! client that calls Guild, what looks through everything that leaves for
//! a workspace, and the rounds that use both.
use super::{
    guild_registrations::{self, GuildRegistrationWorker},
    guild_runs::{self, GuildIntakeWorker, GuildRunWorker},
};
use crate::{
    config::{guild_service, Config},
    guild::{GuildAgentDirectory, GuildAnswerScreen},
    producer_token::{oauth::ClientCredentialsProvider, TokenAsk},
    store::MongoStores,
};
use cma_auth::auth::AuthState;
use cma_trigger::guild_shares::launch::GuildLaunchService;
use std::sync::Arc;

/// All there with the Guild runtime switched on, and none with it off:
/// nothing then calls Guild, and nothing reads what it was told.
#[derive(Default)]
pub(crate) struct GuildWorkers {
    pub registrations: Option<GuildRegistrationWorker>,
    pub runs: Option<GuildRunWorker>,
    pub intake: Option<GuildIntakeWorker>,
}

/// The token comes from the identity source this service signs people in
/// with, asked as the service account configured for Guild. A deployment
/// without such a source has nobody to ask, and does not start with the
/// switch on.
pub(super) fn compose(
    config: &Config,
    stores: &MongoStores,
    auth: &AuthState,
    launches: &Arc<GuildLaunchService>,
) -> Result<GuildWorkers, String> {
    let Some(runtime) = &config.guild.runtime else {
        return Ok(GuildWorkers::default());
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
    let directory = Arc::new(GuildAgentDirectory::new(
        service.url.clone(),
        runtime.runtime_id.clone(),
        tokens,
    )?);
    let screen = Arc::new(GuildAnswerScreen::production());
    let policy = config.guild.launch;
    let registrations =
        guild_registrations::compose(stores, directory.clone(), screen.clone(), policy);
    let (runs, intake) = guild_runs::compose(
        stores,
        directory,
        screen,
        launches.clone(),
        runtime.access_waits,
    );
    Ok(GuildWorkers {
        registrations: Some(registrations),
        runs: Some(runs),
        intake: Some(intake),
    })
}
