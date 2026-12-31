use cma_core_store::agent_log_segments::{
    projection::validate_projection,
    read_observation::{ReadObservation, ReadPort},
    writer_projection::Projection,
    Head, TransactionLogError, MIGRATION, READER,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::{
    bson::{self, Document, RawDocumentBuf},
    ClientSession, Database, SessionCursor,
};
use std::{
    cell::RefCell,
    future::{Future, IntoFuture},
};

thread_local! {
    static OBSERVATIONS: RefCell<Vec<(&'static str, i64, i64)>> = const { RefCell::new(Vec::new()) };
}

struct RecordingProjectionRead;

impl ReadObservation for RecordingProjectionRead {
    fn document(&mut self, _: usize) {
        unreachable!()
    }

    fn complete(&mut self) {
        unreachable!()
    }

    async fn next_in_session(
        &mut self,
        _: &mut SessionCursor<RawDocumentBuf>,
        _: &mut ClientSession,
    ) -> mongodb::error::Result<Option<RawDocumentBuf>> {
        unreachable!()
    }
}

impl ReadPort for RecordingProjectionRead {
    type Observation = Self;
    const SOURCE_KEY_INDEX: &'static str = "unused";

    fn find(_: &str) -> Self::Observation {
        unreachable!()
    }

    fn evidence_lag(kind: &'static str, through: i64, expected: i64) {
        OBSERVATIONS.with_borrow_mut(|log| log.push((kind, through, expected)));
    }

    fn read_agent(_: &Document) -> Result<Agent, SandboxStoreError> {
        unreachable!()
    }

    fn measure_segmented_point<F>(_: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send,
    {
        async { unreachable!() }
    }

    async fn inspect_source_key_index(_: &Database) -> Result<Vec<Document>, &'static str> {
        unreachable!()
    }
}

#[test]
fn projection_observation_precedes_exact_identity_and_aggregate_refusal() {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.runtime_generation = None;
    let head = Head {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 0,
        active_count: 0,
        active_bytes: 0,
        previous_seal: None,
        lifetime_count: 0,
        lifetime_bytes: 0,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 0,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let projection = Projection {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        evidence_generation: "initial".into(),
        through_seq: 0,
        head_revision: 4,
        record: AgentLogProjectionState::default(),
    };
    let row = bson::serialize_to_document(&projection).unwrap();
    let validate = |row| validate_projection::<RecordingProjectionRead>(row, &agent, &head);

    assert_eq!(validate(row.clone()).unwrap(), projection.record);
    assert_eq!(OBSERVATIONS.take(), [("projection", 0, 0)]);

    let mut old_position = row.clone();
    old_position.insert("through_seq", -1_i64);
    assert!(matches!(
        validate(old_position),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(OBSERVATIONS.take(), [("projection", -1, 0)]);

    let mut foreign = row.clone();
    foreign.insert("_id", "agt_other");
    assert!(matches!(
        validate(foreign),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert!(OBSERVATIONS.take().is_empty());

    let mut invalid_aggregate = row;
    invalid_aggregate
        .get_document_mut("record")
        .unwrap()
        .insert("latest_turn", 1_i64);
    assert!(matches!(
        validate(invalid_aggregate),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(detail)))
          if detail == "Agent log projection does not cover the aggregate"
    ));
    assert_eq!(OBSERVATIONS.take(), [("projection", 0, 0)]);
}
