//! The identity source's account events: who is asked whether a person can
//! still sign in, the route that takes the events in, and the rounds that
//! act on them.
use crate::{config::Config, store::MongoStores};
use axum::Router;
use cma_auth::auth::{
    account_notices::{CreditHintSink, IdentityEventIntake},
    AuthState,
};
use cma_trigger::guild_shares::launch::{GuildLaunchOwners, GuildLaunchService};

use layer2_core::account_presence::{AccountPresence, UnaskedAccounts};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{watch, Notify},
    task::JoinHandle,
};

/// Time between two rounds over the notices of one replica. A notice that
/// arrives at this replica is acted on without waiting for it.
const ROUND_PAUSE: Duration = Duration::from_secs(5);
/// Time between two passes over every owner of an active grant.
const PASS_EVERY: Duration = Duration::from_secs(5 * 60);

/// The identity source this process signs people in with, asked directly.
/// Where there is none, nobody can be answered for and no run is taken:
/// there is no setting that takes one unasked.
pub(super) fn presence(auth: &AuthState) -> Arc<dyn AccountPresence> {
    match auth.account_presence() {
        Some(source) => Arc::new(source),
        None => Arc::new(UnaskedAccounts),
    }
}

/// The rounds that end the launch grants of an owner who can no longer
/// sign in. Every replica runs them; their writes are conditional, so
/// replicas do not need to take turns.
pub(crate) struct AccountNoticeWorker {
    owners: GuildLaunchOwners,
    recorded: Arc<Notify>,
}

impl AccountNoticeWorker {
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            let shutdown = crate::shutdown::signalled(shutdown);
            self.owners
                .run(ROUND_PAUSE, PASS_EVERY, &self.recorded, shutdown)
                .await;
        })
    }
}

pub(super) struct AccountNotices {
    /// Empty with the switch off: the path then answers as any unknown one.
    pub router: Router,
    pub worker: Option<AccountNoticeWorker>,
}

/// Composed only with the switch on. Off, no event is taken, none is acted
/// on and nobody is asked about in passes; a run is still held to its
/// owner's account when it is taken.
pub(super) fn compose(
    config: &Config,
    stores: &MongoStores,
    launches: Arc<GuildLaunchService>,
    credit_hints: Option<Arc<dyn CreditHintSink>>,
) -> AccountNotices {
    if !config.guild.identity_events && credit_hints.is_none() {
        return AccountNotices {
            router: Router::new(),
            worker: None,
        };
    }
    let recorded = Arc::new(Notify::new());
    let intake = IdentityEventIntake::new(
        crate::config::identity_events::signing_secret,
        Arc::new(stores.sandbox_model.account_notices()),
        recorded.clone(),
    );
    let intake = match credit_hints.zip(config.credit_stop_service_id.as_ref()) {
        Some((hints, service_id)) => {
            intake.with_credit_hints(hints, service_id.clone(), config.guild.identity_events)
        }
        None => intake,
    };
    let worker = config.guild.identity_events.then(|| AccountNoticeWorker {
        owners: GuildLaunchOwners::new(
            launches,
            Arc::new(stores.sandbox_model.account_notices()),
            Arc::new(stores.sandbox_model.guild_launch_ending()),
        ),
        recorded,
    });
    AccountNotices {
        router: layer1_public::rest::signed_deliveries::account_notices_router(Arc::new(intake)),
        worker,
    }
}
