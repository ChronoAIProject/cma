use crate::{config::Config, store::MongoStores};
use axum::Router;
use cma_trigger::guild_shares::{
    launch::{
        GuildLaunchCommandAuthorizer, GuildLaunchEnding, GuildLaunchGrantService,
        GuildLaunchService,
    },
    GuildShareService, StoredAgents,
};

use cma_conversation_service::agent_command_service::AgentCommandService;
use layer2_core::{
    account_deletion::AccountStanding, account_presence::AccountPresence,
    sandbox::agent_io::AgentCommandAuthorizer,
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle};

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

/// What judges, starts and stops work under launch grants. Built once: the
/// command path, the ending rounds and the rounds that hold grants to their
/// owners' accounts read the same records through it. `presence` is asked
/// whether an owner can still sign in before a run of theirs is taken.
pub(super) fn launches(
    config: &Config,
    stores: &MongoStores,
    standing: Arc<dyn AccountStanding>,
    presence: Arc<dyn AccountPresence>,
    commands: Arc<AgentCommandService>,
) -> Arc<GuildLaunchService> {
    Arc::new(GuildLaunchService::new(
        shares(config, stores, standing.clone()),
        Arc::new(stores.sandbox_model.guild_launch_grants()),
        Arc::new(stores.sandbox_model.guild_launch_uses()),
        Arc::new(stores.sandbox_model.guild_launch_marks()),
        standing,
        presence,
        commands,
        stores.sandbox_model.clone(),
        config.guild.launch,
    ))
}

/// Judges queued commands before they run. One admitted under a launch grant
/// is judged by that grant's records; every other command goes to `others`
/// exactly as before. Nothing here admits a launch: no interface does yet.
pub(super) fn command_authorizer(
    launches: Arc<GuildLaunchService>,
    others: Arc<dyn AgentCommandAuthorizer>,
) -> Arc<dyn AgentCommandAuthorizer> {
    Arc::new(GuildLaunchCommandAuthorizer::new(launches, others))
}

/// Time between two ending rounds of one replica.
const ENDING_PAUSE: Duration = Duration::from_secs(5);

/// The rounds that end launch grants, stop what they started and act on a
/// stop recorded against a use. Every replica runs them; their writes are
/// conditional, so replicas do not need to take turns.
pub(crate) struct GuildLaunchEndingWorker(GuildLaunchEnding);

impl GuildLaunchEndingWorker {
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            self.0
                .run(ENDING_PAUSE, crate::shutdown::signalled(shutdown))
                .await;
        })
    }
}

/// Composed whenever shares are enabled, whether or not launches are: work
/// that began must stay stoppable after launches are switched off. With
/// shares off their collections are not verified at startup, so nothing
/// reads them.
pub(super) fn ending(
    config: &Config,
    stores: &MongoStores,
    launches: Arc<GuildLaunchService>,
) -> Option<GuildLaunchEndingWorker> {
    config.features.guild_shares.then(|| {
        GuildLaunchEndingWorker(GuildLaunchEnding::new(
            launches,
            Arc::new(stores.sandbox_model.guild_launch_ending()),
            stores.sandbox_model.clone(),
            config.guild.launch_approval_wait,
        ))
    })
}

/// The routes are always mounted. With the shares switch off the service
/// admits no new share, and with the launch switch off it gives no launch
/// grant; reading, cancelling and revoking stay available either way.
///
/// `presence` is asked about an owner before a grant of theirs is written,
/// the same source a run is held to when it is taken.
pub(super) fn router(
    config: &Config,
    stores: &MongoStores,
    standing: Arc<dyn AccountStanding>,
    presence: Arc<dyn AccountPresence>,
) -> Router {
    let shares = shares(config, stores, standing.clone());
    let grants = Arc::new(GuildLaunchGrantService::new(
        shares.clone(),
        Arc::new(stores.sandbox_model.guild_launch_grants()),
        Arc::new(stores.sandbox_model.guild_launch_uses()),
        standing,
        presence,
        config.guild.launch,
    ));
    layer1_public::rest::guild_shares_router(shares, grants)
}
