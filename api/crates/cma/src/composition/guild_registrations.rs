//! Telling Guild workspaces of the shares made with them: the rounds that
//! keep each workspace told.
use crate::{
    guild::{GuildAgentDirectory, GuildAnswerScreen},
    store::{MongoSandboxStore, MongoStores},
};
use cma_trigger::guild_shares::{
    launch::GuildLaunchPolicy,
    work::{GuildRegistrar, ScreenedNames, StoredTitles},
};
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

pub(super) fn compose(
    stores: &MongoStores,
    directory: Arc<GuildAgentDirectory>,
    screen: Arc<GuildAnswerScreen>,
    policy: GuildLaunchPolicy,
    result_values: bool,
) -> GuildRegistrationWorker {
    let rounds = rounds(&stores.sandbox_model, directory, screen, policy);
    GuildRegistrationWorker(rounds.handing_in_values(result_values))
}

/// The rounds over the records in `model`. The name an owner gave an
/// Agent is looked through before a workspace is told it: every member
/// of the workspace reads it. `policy` is what launches are judged by
/// here: a share is listed as taking work only while it would start it.
pub(crate) fn rounds(
    model: &Arc<MongoSandboxStore>,
    directory: Arc<GuildAgentDirectory>,
    screen: Arc<GuildAnswerScreen>,
    policy: GuildLaunchPolicy,
) -> GuildRegistrar {
    let ending = Arc::new(model.guild_launch_ending());
    let names = ScreenedNames {
        names: Arc::new(StoredTitles(model.clone())),
        screen,
    };
    GuildRegistrar::new(
        Arc::new(model.guild_shares()),
        Arc::new(model.guild_launch_grants()),
        ending.clone(),
        ending,
        Arc::new(names),
        Arc::new(model.guild_registrations()),
        directory,
        policy,
    )
}
