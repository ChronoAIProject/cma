//! Qualify source-key reads with CMA's existing index inspection and accounting.
#[cfg(test)]
use super::Head;
#[cfg(test)]
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::{
    migrations::agent_log_source_keys,
    mongo_read_telemetry::Read,
    task_audit::{measure_evidence_read, EvidenceRead},
};
use cma_core_store::agent_log_segments::read_observation::{ReadObservation, ReadPort};
#[cfg(test)]
use cma_core_store::agent_log_segments::source_keys;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{Document, RawDocumentBuf},
    ClientSession, Database, SessionCursor,
};
use std::future::{Future, IntoFuture};

pub struct CmaReadPort;

pub struct CmaReadObservation(Read);

impl ReadObservation for CmaReadObservation {
    fn document(&mut self, encoded_bytes: usize) {
        self.0.document(encoded_bytes);
    }

    fn complete(&mut self) {
        self.0.complete();
    }

    fn next_in_session<'a>(
        &'a mut self,
        cursor: &'a mut SessionCursor<RawDocumentBuf>,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<Option<RawDocumentBuf>>> + Send + 'a {
        self.0.next_in_session(cursor, session)
    }
}

impl ReadPort for CmaReadPort {
    type Observation = CmaReadObservation;
    const SOURCE_KEY_INDEX: &'static str = agent_log_source_keys::INDEX;

    fn find(collection: &str) -> Self::Observation {
        CmaReadObservation(Read::find(collection))
    }

    fn evidence_lag(kind: &'static str, through: i64, expected: i64) {
        super::telemetry::lag(kind, through, expected);
    }

    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError> {
        crate::store::agents::read_agent(document)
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

#[cfg(test)]
pub(super) async fn prove(
    database: &Database,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), TransactionLogError> {
    source_keys::prove::<CmaReadPort>(database, None, head, session, snapshot, None, None).await
}
