use cma_core_store::agent_log_segments::{
    active_proof::prepare::read_database,
    read_observation::{ReadObservation, ReadPort},
    Head, TransactionLogError, MIGRATION, READER,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{Document, RawDocumentBuf},
    Client, ClientSession, Database, SessionCursor,
};
use std::future::{Future, IntoFuture};

struct NoRead;

impl ReadObservation for NoRead {
    fn document(&mut self, _encoded_bytes: usize) {
        panic!("certificate admission must refuse before reading a document");
    }

    fn complete(&mut self) {
        panic!("certificate admission must refuse before completing a read");
    }

    async fn next_in_session(
        &mut self,
        _cursor: &mut SessionCursor<RawDocumentBuf>,
        _session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<RawDocumentBuf>> {
        panic!("certificate admission must refuse before advancing a cursor");
    }
}

impl ReadPort for NoRead {
    type Observation = Self;
    const SOURCE_KEY_INDEX: &'static str = "unused";

    fn find(_collection: &str) -> Self::Observation {
        panic!("certificate admission must refuse before starting a read");
    }

    fn evidence_lag(_kind: &'static str, _through: i64, _expected: i64) {
        panic!("certificate admission must refuse before measuring lag");
    }

    fn read_agent(_document: &Document) -> Result<Agent, SandboxStoreError> {
        panic!("certificate admission must refuse before decoding an Agent");
    }

    fn measure_segmented_point<F>(_read: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send,
    {
        async { panic!("certificate admission must refuse before the measured query") }
    }

    async fn inspect_source_key_index(_database: &Database) -> Result<Vec<Document>, &'static str> {
        panic!("certificate admission must refuse before inspecting indexes");
    }
}

#[tokio::test]
async fn certificate_read_refuses_unsigned_overflow_before_the_measured_query() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    let database = client.database("certificate_fixture");
    let mut session = client.start_session().await.unwrap();
    let head = Head {
        agent_id: "agt_prepare".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let result = read_database::<NoRead>(
        &database,
        &head,
        9_223_372_036_854_775_808,
        &mut session,
        false,
    )
    .await;
    assert!(matches!(
        result,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "Agent log segment identity, format or integrity is invalid"
    ));
}
