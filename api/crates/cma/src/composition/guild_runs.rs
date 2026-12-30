//! Carrying the work shares take from Guild workspaces: the rounds that
//! find it, and the rounds that ask for it, start the Agent, keep the
//! workspace told, and tell it how the work came out.
use crate::{
    guild::{GuildAgentDirectory, GuildAnswerScreen},
    store::{MongoSandboxStore, MongoStores},
};
use cma_trigger::guild_shares::{
    launch::GuildLaunchService,
    work::{GuildAccessWaits, GuildRunner, GuildWorkIntake, StoredTurns},
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle};

/// Time between two rounds of one replica.
const ROUND_PAUSE: Duration = Duration::from_secs(5);
/// The same for the rounds that find work. Guild gives work it offered
/// to someone else after a while, so what it says is acted on soon.
const INTAKE_PAUSE: Duration = Duration::from_secs(2);

/// Every replica runs the rounds. A record is worked on by the replica
/// that claimed it, so replicas do not need to take turns.
pub(crate) struct GuildRunWorker(Arc<GuildRunner>);

impl GuildRunWorker {
    pub(super) fn questions(&self) -> Arc<dyn cma_trigger::guild_shares::work::GuildQuestionTool> {
        self.0.clone()
    }

    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            self.0
                .run(ROUND_PAUSE, crate::shutdown::signalled(shutdown))
                .await;
        })
    }
}

/// The rounds that act on what Guild said has changed, and look for the
/// work a workspace has open. Every replica runs them. An event, and a
/// workspace that is due, is worked on by the replica that claimed it.
pub(crate) struct GuildIntakeWorker(GuildWorkIntake);

impl GuildIntakeWorker {
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            self.0
                .run(INTAKE_PAUSE, crate::shutdown::signalled(shutdown))
                .await;
        })
    }
}

pub(super) fn compose(
    stores: &MongoStores,
    directory: Arc<GuildAgentDirectory>,
    screen: Arc<GuildAnswerScreen>,
    launches: Arc<GuildLaunchService>,
    access_waits: bool,
) -> (GuildRunWorker, GuildIntakeWorker) {
    let model = &stores.sandbox_model;
    let (runner, intake) = rounds(model, directory, screen, launches, access_waits);
    (GuildRunWorker(runner), GuildIntakeWorker(intake))
}

/// The rounds over the records in `model`. Work that is found is offered
/// to the rounds that carry it. With `access_waits`, more of it may begin
/// to wait for access.
pub(crate) fn rounds(
    model: &Arc<MongoSandboxStore>,
    directory: Arc<GuildAgentDirectory>,
    screen: Arc<GuildAnswerScreen>,
    launches: Arc<GuildLaunchService>,
    access_waits: bool,
) -> (Arc<GuildRunner>, GuildWorkIntake) {
    let turns = StoredTurns {
        agents: model.clone(),
        logs: model.clone(),
    };
    let runs = Arc::new(model.guild_runs());
    let roster = Arc::new(model.guild_registrations());
    let runner = Arc::new(GuildRunner::new(
        runs.clone(),
        directory.clone(),
        launches,
        Arc::new(turns),
        screen,
        roster.clone(),
        GuildAccessWaits {
            begin: access_waits,
            requests: model.clone(),
            waits: Arc::new(model.guild_waits()),
        },
    ));
    let intake = GuildWorkIntake::new(
        Arc::new(model.guild_work_events()),
        roster,
        runs,
        directory,
        runner.clone(),
    );
    (runner, intake)
}
