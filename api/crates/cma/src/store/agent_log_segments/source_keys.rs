//! Qualify source-key reads with CMA's existing index inspection and accounting.
use super::{capture::preview_budget::PreviewBudget, Head};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    migrations::agent_log_source_keys,
    mongo_read_telemetry::Read,
    sandbox_mongo::MongoSandboxStore,
    task_audit::{measure_evidence_read, EvidenceRead},
};
use cma_core_store::agent_log_segments::{
    read_observation::{ReadObservation, ReadPort},
    source_keys,
};
use mongodb::{bson::Document, ClientSession, Database};
use std::future::{Future, IntoFuture};

pub(in crate::store) struct CmaReadPort;

pub(in crate::store) struct CmaReadObservation(Read);

impl ReadObservation for CmaReadObservation {
    fn document(&mut self, encoded_bytes: usize) {
        self.0.document(encoded_bytes);
    }

    fn complete(&mut self) {
        self.0.complete();
    }
}

impl ReadPort for CmaReadPort {
    type Observation = CmaReadObservation;
    const SOURCE_KEY_INDEX: &'static str = agent_log_source_keys::INDEX;

    fn find(collection: &str) -> Self::Observation {
        CmaReadObservation(Read::find(collection))
    }

    fn measure_segmented_point<F>(read: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send,
    {
        measure_evidence_read(EvidenceRead::SegmentedPoint, read)
    }

    fn inspect_source_key_index(
        database: &Database,
    ) -> impl Future<Output = Result<Vec<Document>, &'static str>> + Send {
        agent_log_source_keys::inspect(database)
    }
}

pub(in crate::store) async fn require_index(
    database: &Database,
    budget: Option<&mut PreviewBudget>,
) -> Result<(), TransactionLogError> {
    source_keys::require_index(database, budget).await
}

pub(in crate::store) async fn require_index_cached(
    store: &MongoSandboxStore,
    budget: Option<&mut PreviewBudget>,
) -> Result<(), TransactionLogError> {
    let database = store.client.database(&store.agent_log.namespace().db);
    source_keys::require_index_cached(&database, &store.source_keys_index_verified, budget).await
}

pub(super) async fn prove(
    database: &Database,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), TransactionLogError> {
    prove_budgeted(database, head, session, snapshot, None).await
}

pub(super) async fn prove_budgeted(
    database: &Database,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
) -> Result<(), TransactionLogError> {
    source_keys::prove(database, None, head, session, snapshot, budget, None).await
}

pub(super) async fn prove_for_store(
    store: &MongoSandboxStore,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
    prefetched_outside: Option<bool>,
) -> Result<(), TransactionLogError> {
    let database = store.client.database(&store.agent_log.namespace().db);
    source_keys::prove(
        &database,
        Some(&store.source_keys_index_verified),
        head,
        session,
        snapshot,
        budget,
        prefetched_outside,
    )
    .await
}
