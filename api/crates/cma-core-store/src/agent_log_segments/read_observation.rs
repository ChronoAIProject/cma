//! Application-supplied read accounting and index catalog inspection.

use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{Document, RawDocumentBuf},
    ClientSession, Database, SessionCursor,
};
use std::future::{Future, IntoFuture};

pub trait ReadObservation: Send {
    fn document(&mut self, encoded_bytes: usize);
    fn complete(&mut self);

    fn next_in_session<'a>(
        &'a mut self,
        cursor: &'a mut SessionCursor<RawDocumentBuf>,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<Option<RawDocumentBuf>>> + Send + 'a;
}

pub trait ReadPort: Send + Sync {
    type Observation: ReadObservation;
    const SOURCE_KEY_INDEX: &'static str;

    fn find(collection: &str) -> Self::Observation;

    fn evidence_lag(kind: &'static str, through: i64, expected: i64);

    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError>;

    fn measure_segmented_point<F>(read: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send;

    fn inspect_source_key_index(
        database: &Database,
    ) -> impl Future<Output = Result<Vec<Document>, &'static str>> + Send;
}
