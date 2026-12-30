//! Bind Platform runtime switches to application schema and terminal guards.

use cma_platform::{
    activity::ActivityRecord,
    runtime_switches::SwitchFailure,
    switch_storage::mongo::{RuntimeSwitchBackend, UncertainSwitchSession},
};
use mongodb::{ClientSession, Database};

use super::transaction_terminal::{kill_session, GuardedSession, GuardedTerminal as _};

pub(in crate::store) mod schema;

#[cfg(test)]
mod mongo_tests;

pub(super) use cma_platform::switch_storage::mongo::unavailable;
pub(crate) use cma_platform::switch_storage::mongo::{RuntimeSwitchActivityProjection, SeedPlan};
#[cfg(test)]
use cma_platform::switch_storage::rows;

pub(crate) type MongoRuntimeSwitchStore =
    cma_platform::switch_storage::mongo::MongoRuntimeSwitchStore<CmaRuntimeSwitchBackend>;

pub(crate) struct CmaRuntimeSwitchBackend;

#[async_trait::async_trait]
impl RuntimeSwitchBackend for CmaRuntimeSwitchBackend {
    const SETTINGS: &'static str = schema::SETTINGS;
    const CHANGES: &'static str = schema::CHANGES;
    const CHECKPOINTS: &'static str = schema::CHECKPOINTS;

    type UncertainSession = GuardedSession;

    async fn check_transaction_topology(database: &Database) -> Result<(), SwitchFailure> {
        super::sandbox_mongo::require_transaction_topology(database)
            .await
            .map_err(|_| SwitchFailure::Unavailable)
    }

    async fn pending_schema(database: &Database) -> Result<usize, &'static str> {
        schema::pending(database).await
    }

    async fn commit(session: &mut ClientSession) -> mongodb::error::Result<()> {
        session.commit_guarded().await
    }

    async fn abort(session: &mut ClientSession) -> mongodb::error::Result<()> {
        session.abort_guarded().await
    }

    fn guard_uncertain(session: ClientSession) -> Self::UncertainSession {
        GuardedSession::new(session, true)
    }

    async fn insert_activity(
        database: &Database,
        record: &ActivityRecord,
        committed_at_ms: i64,
    ) -> Result<(), SwitchFailure> {
        super::activity::insert_runtime_switch_activity(database, record, committed_at_ms).await
    }
}

impl UncertainSwitchSession for GuardedSession {
    async fn kill(&self) -> mongodb::error::Result<()> {
        let client = self.client();
        kill_session(&client, self.id()).await
    }

    fn disarm(self) {
        GuardedSession::disarm(self);
    }
}
