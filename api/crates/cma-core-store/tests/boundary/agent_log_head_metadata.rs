use cma_core_store::agent_log_segments::{
    read_observation::{ReadObservation, ReadPort},
    reads::{
        certified::require_current_agent,
        metadata::{read_head_inner, PrefetchedHead},
    },
    Head, TransactionLogError, FORMAT, MIGRATION, READER,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{self, doc, Document, RawDocumentBuf},
    Client, ClientSession, Database, SessionCursor,
};
use std::future::{Future, IntoFuture};

struct PrefetchedOnly;

impl ReadObservation for PrefetchedOnly {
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

impl ReadPort for PrefetchedOnly {
    type Observation = Self;
    const SOURCE_KEY_INDEX: &'static str = "unused";

    fn find(_: &str) -> Self::Observation {
        unreachable!()
    }
    fn evidence_lag(_: &'static str, _: i64, _: i64) {
        unreachable!()
    }
    fn read_agent(_: &Document) -> Result<Agent, SandboxStoreError> {
        let mut agent = super::retained_decisions::agent();
        agent.conversation.last_seq = 1;
        Ok(agent)
    }
    fn measure_segmented_point<F>(_: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send,
    {
        async { panic!("the prefetched refusal must precede any measured query") }
    }
    async fn inspect_source_key_index(_: &Database) -> Result<Vec<Document>, &'static str> {
        panic!("the prefetched refusal must precede any source key verification")
    }
}

fn head(incarnation: &str) -> Head {
    Head {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: incarnation.into(),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: 12,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: 12,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

#[tokio::test]
async fn captured_audit_precedes_head_and_capacity_checks() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    let db = client.database("metadata_fixture");
    let mut session = client.start_session().await.unwrap();
    let incarnation = "a".repeat(64);
    let aggregate = doc! {
        "document_schema_version": 2_i64, "agent_log_format": FORMAT,
        "agent_log_incarnation": &incarnation, "agent_log_head_revision": 4_i64,
    };
    let head = head(&incarnation);
    let row = bson::serialize_to_document(&head).unwrap();
    for (audit, head_row, seals, limit, reason) in [
        (
            Some(doc! {"incarnation": &incarnation}),
            None,
            None,
            Some((0, 0)),
            "audit",
        ),
        (
            None,
            Some(row.clone()),
            Some(Some(doc! {"_id": "unexpected"})),
            Some((0, 0)),
            "capacity",
        ),
        (
            None,
            Some(row.clone()),
            Some(Some(doc! {"_id": "unexpected"})),
            None,
            "corrupt",
        ),
        (None, Some(row), Some(None), None, "corrupt"),
    ] {
        let result = read_head_inner::<PrefetchedOnly>(
            &db,
            None,
            &aggregate,
            &mut session,
            false,
            limit,
            None,
            Some(PrefetchedHead {
                head: head_row,
                corrupt_audit: audit,
                unexpected_seal: seals,
                creation: Some(None),
                outside: None,
                segments_empty: false,
            }),
        )
        .await;
        match reason {
            "audit" => assert!(
                matches!(result, Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "Agent log is quarantined by an integrity audit")
            ),
            "capacity" => assert!(matches!(
                result,
                Err(TransactionLogError::Domain(
                    SandboxStoreError::AgentLogCapacityExceeded
                ))
            )),
            _ => assert!(
                matches!(result, Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "Agent log segment identity, format or integrity is invalid")
            ),
        }
    }
}

#[test]
fn a_certificate_is_read_only_for_the_agent_at_this_exact_head() {
    let incarnation = "a".repeat(64);
    let head = head(&incarnation);
    let row = |version: i64, incarnation: &str, revision: i64| {
        doc! {
            "document_schema_version": version, "agent_log_format": FORMAT,
            "agent_log_incarnation": incarnation, "agent_log_head_revision": revision,
        }
    };
    let mut agent = super::retained_decisions::agent();
    agent.conversation.last_seq = 1;
    let refusal = |result: Result<(), TransactionLogError>| match result {
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message))) => message,
        _ => panic!("the row must be refused as corrupt"),
    };
    const FOREIGN: &str = "Agent log segment identity, format or integrity is invalid";
    let current = row(2, &incarnation, 4);
    require_current_agent(&agent, &current, &head).unwrap();
    for other in [
        row(2, &"b".repeat(64), 4),
        row(2, &incarnation, 5),
        doc! {"document_schema_version": 1_i64},
    ] {
        assert_eq!(
            refusal(require_current_agent(&agent, &other, &head)),
            FOREIGN
        );
    }
    let unsupported = row(3, &incarnation, 4);
    assert_eq!(
        refusal(require_current_agent(&agent, &unsupported, &head)),
        "unsupported Agent document schema version"
    );
    agent.conversation.last_seq = 2;
    assert_eq!(
        refusal(require_current_agent(&agent, &current, &head)),
        FOREIGN
    );
    // The identity is refused before the format fields are read.
    agent.conversation.last_seq = 1;
    agent.id = layer2_core::ids::AgentId("agt_other".into());
    for row in [&current, &unsupported] {
        assert_eq!(refusal(require_current_agent(&agent, row, &head)), FOREIGN);
    }
}
