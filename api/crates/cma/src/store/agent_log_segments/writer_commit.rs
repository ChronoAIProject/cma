//! Bind the shared publication to the application's transactions and Agent encoding.
use super::transaction_scope::TransactionIdentity;
use crate::store::{
    agent_log_integrity::TransactionLogError,
    agents::agent_replacement_fields,
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome, MongoSandboxStore},
    transaction_terminal::GuardedTerminal as _,
};
use cma_core_store::agent_log_segments::{writer_commit as shared, writer_transactions};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{bson::Document, error::Error, ClientSession};

pub(in crate::store) use shared::{
    persist, plan_persist_writes, prepare, publish_captured, publish_existing, publish_prepared,
    AggregateUpdate, PublicationInput, Recorded,
};
pub(in crate::store) type PreparedPublication = shared::PreparedPublication<TransactionIdentity>;

pub(in crate::store) struct GuardedTransactions;

impl writer_transactions::WriterTransactions for GuardedTransactions {
    // formal: no decision — Start the application's guarded transaction.
    fn begin(session: &mut ClientSession) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(start_transaction(session))
    }

    // formal: no decision — Commit with the application's bounded retries.
    fn commit(session: &mut ClientSession) -> BoxFuture<'_, CommitOutcome> {
        Box::pin(commit_transaction(session))
    }

    // formal: no decision — Abort without reporting an unacknowledged abort.
    fn abort(session: &mut ClientSession) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = session.abort_guarded().await;
        })
    }
}

impl shared::PublicationStore for MongoSandboxStore {
    type Transactions = GuardedTransactions;

    // formal: no decision — Supply the application's own encoding of an Agent row.
    fn replacement_fields(agent: &Agent) -> Result<Document, SandboxStoreError> {
        agent_replacement_fields(agent)
    }
}

#[cfg(test)]
#[path = "writer_persist_tests.rs"]
mod tests;
