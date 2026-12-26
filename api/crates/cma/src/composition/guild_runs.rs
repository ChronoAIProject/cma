//! Carrying the work shares take from Guild workspaces: the rounds that
//! ask for it, start the Agent, keep the workspace told, and tell it how
//! the work came out.
use crate::{
    guild::{GuildAgentDirectory, GuildAnswerScreen},
    store::MongoStores,
};
use layer2_core::guild_shares::{
    launch::GuildLaunchService,
    work::{GuildRunner, StoredTurns},
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle};

/// Time between two rounds of one replica.
const ROUND_PAUSE: Duration = Duration::from_secs(5);

/// Every replica runs the rounds. A record is worked on by the replica
/// that claimed it, so replicas do not need to take turns.
pub(crate) struct GuildRunWorker(GuildRunner);

impl GuildRunWorker {
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            self.0
                .run(ROUND_PAUSE, crate::shutdown::signalled(shutdown))
                .await;
        })
    }
}

/// Nothing offers work to a share yet, so the rounds find no record to
/// work on.
pub(super) fn compose(
    stores: &MongoStores,
    directory: Arc<GuildAgentDirectory>,
    screen: Arc<GuildAnswerScreen>,
    launches: Arc<GuildLaunchService>,
) -> GuildRunWorker {
    let model = &stores.sandbox_model;
    let turns = StoredTurns {
        agents: model.clone(),
        logs: model.clone(),
    };
    GuildRunWorker(GuildRunner::new(
        Arc::new(model.guild_runs()),
        directory,
        launches,
        Arc::new(turns),
        screen,
        Arc::new(model.guild_registrations()),
    ))
}
