//! Bind the shared publication to the application's transactions, Agent encoding and write batch.
use super::transaction_scope::TransactionIdentity;
use crate::store::{
    agent_log_integrity::TransactionLogError,
    agents::agent_replacement_fields,
    native_retirement_action::bulk_batch::{
        raw_doc_to_exact_document, RetirementWriteBatch, WriteCheck, WriteErrorClass,
    },
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome, MongoSandboxStore},
    sandbox_transactions::ApplyError,
    transaction_terminal::GuardedTerminal as _,
};
use cma_core_store::agent_log_segments::{writer_commit as shared, writer_transactions};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{Document, RawDocumentBuf},
    error::Error,
    ClientSession, Namespace,
};

#[cfg(test)]
pub(in crate::store) use shared::persist;
pub(in crate::store) use shared::{
    plan_persist_writes, prepare, publish_captured, publish_existing, publish_prepared,
    AggregateUpdate, PublicationInput, Recorded,
};
pub(in crate::store) type PreparedPublication = shared::PreparedPublication<TransactionIdentity>;

pub struct GuardedTransactions;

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

impl shared::PublicationBatch for RetirementWriteBatch {
    // formal: no decision — Queue the exact bytes of one log row.
    fn insert_row(
        &mut self,
        rows: Namespace,
        row: &RawDocumentBuf,
    ) -> Result<(), TransactionLogError> {
        let document = raw_doc_to_exact_document(row).map_err(|error| match error {
            ApplyError::Domain(error) => TransactionLogError::Domain(error),
            ApplyError::Driver(error) => TransactionLogError::Driver(error),
        })?;
        self.insert(rows, document);
        Ok(())
    }

    // formal: no decision — Queue one insert with the log's error class.
    fn insert(&mut self, rows: Namespace, document: Document) {
        self.push_insert(rows, document, WriteErrorClass::SegmentedLog);
    }

    // formal: no decision — Queue one update that must match one row.
    fn update(&mut self, rows: Namespace, filter: Document, update: Document) {
        let class = WriteErrorClass::SegmentedLog;
        self.push_update_one(rows, filter, update, false, WriteCheck::MatchedOne, class);
    }

    // formal: no decision — Queue one replacement that must match one row.
    fn replace(&mut self, rows: Namespace, filter: Document, document: Document) {
        let class = WriteErrorClass::SegmentedLog;
        self.push_replace_one(rows, filter, document, false, WriteCheck::MatchedOne, class);
    }

    // formal: no decision — Queue the proof as a replacement or a first row.
    fn put_proof(&mut self, rows: Namespace, filter: Document, document: Document) {
        let check = WriteCheck::MatchedOneOrUpserted;
        self.push_replace_one(
            rows,
            filter,
            document,
            true,
            check,
            WriteErrorClass::Default,
        );
    }
}

#[cfg(test)]
#[path = "writer_persist_tests.rs"]
mod tests;
