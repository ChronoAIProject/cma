//! Bind Core Store certificate preparation to the application's transaction guard.

use super::CmaReadPort;
#[cfg(test)]
use super::{ActiveProof, COLLECTION};
use crate::store::{
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
#[cfg(test)]
use cma_core_store::agent_log_segments::active_proof::prepare as core_prepare;
use cma_core_store::agent_log_segments::active_proof::prepare_command::{
    self, rules::CommitDisposition, PrepareTransaction,
};
use futures_util::future::BoxFuture;
use mongodb::{Client, ClientSession, Database};

pub(in crate::store) struct Transaction;

impl PrepareTransaction for Transaction {
    // formal: no decision — Use the original transaction options.
    fn start<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, mongodb::error::Result<()>> {
        Box::pin(start_transaction(session))
    }

    // formal: no decision — Preserve the original guarded abort.
    fn abort<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let _ = session.abort_guarded().await;
        })
    }

    // formal: core — Distinguish an acknowledged, an uncertain and a refused commit. | MongoDB transaction and error | Translate the original commit outcome once. | agent_log_segments::active_proof::prepare_command::rules::permits_readback
    fn commit<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, CommitDisposition> {
        Box::pin(async move {
            match commit_transaction(session).await {
                CommitOutcome::Committed => CommitDisposition::Committed,
                CommitOutcome::Unknown(_) => CommitDisposition::Unknown,
                _ => CommitDisposition::Refused,
            }
        })
    }
}

pub(in crate::store) async fn prepare(
    client: &Client,
    database: &Database,
    agent_id: &str,
) -> Result<i64, &'static str> {
    prepare_command::prepare::<CmaReadPort>(client, database, agent_id, &Transaction).await
}

#[cfg(test)]
#[path = "prepare_tests.rs"]
mod tests;
