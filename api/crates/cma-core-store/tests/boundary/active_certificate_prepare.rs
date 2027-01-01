use cma_core_store::agent_log_reader_rules::PreparedActiveProof;
use cma_core_store::agent_log_segments::{
    active_proof::{
        prepare::{
            current::{current_with_store, CurrentStore},
            publication::{publish_with_store, PublicationStore},
            read_database,
            rules::prepared_leaves,
            tail::{collect_leaves, TailRows},
            transaction::{prepare_with_store, PreparationStore},
        },
        ActiveProof,
    },
    digest,
    read_observation::{ReadObservation, ReadPort},
    Head, TransactionLogError, MIGRATION, READER,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use mongodb::{
    bson::{Binary, Document, RawDocumentBuf},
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
    let head = certificate_head();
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

fn certificate_head() -> Head {
    Head {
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
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PreparationCall {
    Current(String),
    Read(String, u64),
    Scan(String, i64),
    Publish(String, i64, i64, Binary),
}

struct RecordingPreparation {
    calls: Vec<PreparationCall>,
    agent: Agent,
    head: Head,
    retained: Option<Binary>,
    leaves: Binary,
    refuse_read: bool,
    refuse_scan: bool,
}

impl PreparationStore for RecordingPreparation {
    async fn current(&mut self, agent_id: &str) -> Result<(Agent, Head), TransactionLogError> {
        self.calls.push(PreparationCall::Current(agent_id.into()));
        Ok((self.agent.clone(), self.head.clone()))
    }

    async fn read_certificate(
        &mut self,
        head: &Head,
        agent_revision: u64,
    ) -> Result<Option<Binary>, TransactionLogError> {
        self.calls
            .push(PreparationCall::Read(head.agent_id.clone(), agent_revision));
        if self.refuse_read {
            return Err(SandboxStoreError::NotFound.into());
        }
        Ok(self.retained.clone())
    }

    async fn scan_leaves(
        &mut self,
        agent: &Agent,
        head: &Head,
    ) -> Result<Binary, TransactionLogError> {
        self.calls
            .push(PreparationCall::Scan(agent.id.to_string(), head.last_seq));
        if self.refuse_scan {
            return Err(SandboxStoreError::AgentLogCapacityExceeded.into());
        }
        Ok(self.leaves.clone())
    }

    async fn publish_certificate(
        &mut self,
        agent: &Agent,
        proof: &ActiveProof,
    ) -> Result<(), TransactionLogError> {
        self.calls.push(PreparationCall::Publish(
            agent.id.to_string(),
            proof.head().revision,
            proof.agent_revision(),
            proof.leaves().clone(),
        ));
        Ok(())
    }
}

fn recording_fixture() -> RecordingPreparation {
    let mut agent = super::retained_decisions::agent();
    agent.revision = 9;
    let mut head = certificate_head();
    head.agent_id = agent.id.to_string();
    RecordingPreparation {
        calls: Vec::new(),
        agent,
        head,
        retained: None,
        leaves: digest::binary(vec![8; 32]),
        refuse_read: false,
        refuse_scan: false,
    }
}

fn expected_read_calls() -> Vec<PreparationCall> {
    vec![
        PreparationCall::Current("agt_fixture".into()),
        PreparationCall::Read("agt_fixture".into(), 9),
        PreparationCall::Scan("agt_fixture".into(), 1),
    ]
}

#[test]
fn prepared_certificate_uses_the_exact_original_leaf_stream() {
    let bytes = [7, 8];
    assert_eq!(prepared_leaves(None, &bytes), PreparedActiveProof::Publish);
    assert_eq!(
        prepared_leaves(Some((true, &bytes)), &bytes),
        PreparedActiveProof::Retain
    );
    assert_eq!(
        prepared_leaves(Some((true, &[7, 9])), &bytes),
        PreparedActiveProof::Conflict
    );
    assert_eq!(
        prepared_leaves(Some((false, &bytes)), &bytes),
        PreparedActiveProof::Conflict
    );
}

#[tokio::test]
async fn preparation_scans_before_publishing_and_leaves_matching_evidence_in_place() {
    let mut fixture = recording_fixture();
    let proof = prepare_with_store(&mut fixture, "agt_fixture")
        .await
        .unwrap();
    assert_eq!(proof.head(), &fixture.head);
    assert_eq!(proof.agent_revision(), 9);
    assert_eq!(proof.leaves().bytes, [8; 32]);
    let mut expected = expected_read_calls();
    expected.push(PreparationCall::Publish(
        "agt_fixture".into(),
        4,
        9,
        digest::binary(vec![8; 32]),
    ));
    assert_eq!(fixture.calls, expected);

    fixture.calls.clear();
    fixture.retained = Some(digest::binary(vec![8; 32]));
    let retained = prepare_with_store(&mut fixture, "agt_fixture")
        .await
        .unwrap();
    assert_eq!(retained, proof);
    assert_eq!(fixture.calls, expected_read_calls());
}

#[tokio::test]
async fn preparation_refuses_read_scan_and_leaf_conflicts_before_publication() {
    let mut fixture = recording_fixture();
    fixture.refuse_read = true;
    let read = prepare_with_store(&mut fixture, "agt_fixture").await;
    assert!(matches!(
        read,
        Err(TransactionLogError::Domain(SandboxStoreError::NotFound))
    ));
    assert_eq!(fixture.calls, expected_read_calls()[..2]);

    fixture.calls.clear();
    fixture.refuse_read = false;
    fixture.refuse_scan = true;
    fixture.retained = Some(digest::binary(vec![7; 32]));
    let scan = prepare_with_store(&mut fixture, "agt_fixture").await;
    assert!(matches!(
        scan,
        Err(TransactionLogError::Domain(
            SandboxStoreError::AgentLogCapacityExceeded
        ))
    ));
    assert_eq!(fixture.calls, expected_read_calls());

    fixture.calls.clear();
    fixture.refuse_scan = false;
    let conflict = prepare_with_store(&mut fixture, "agt_fixture").await;
    assert!(matches!(
        conflict,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "Agent log segment identity, format or integrity is invalid"
    ));
    assert_eq!(fixture.calls, expected_read_calls());
}

#[derive(Debug, Eq, PartialEq)]
enum PublicationCall {
    Head(Head),
    Agent(String, i64, Head),
    Persist(ActiveProof),
}

struct RecordingPublication {
    calls: Vec<PublicationCall>,
    matched_head: u64,
    matched_agent: u64,
}

impl PublicationStore for RecordingPublication {
    async fn fence_head(&mut self, head: &Head) -> Result<u64, TransactionLogError> {
        self.calls.push(PublicationCall::Head(head.clone()));
        Ok(self.matched_head)
    }

    async fn fence_agent(
        &mut self,
        agent_id: &str,
        revision: i64,
        head: &Head,
    ) -> Result<u64, TransactionLogError> {
        self.calls.push(PublicationCall::Agent(
            agent_id.into(),
            revision,
            head.clone(),
        ));
        Ok(self.matched_agent)
    }

    async fn persist(&mut self, proof: &ActiveProof) -> Result<(), TransactionLogError> {
        self.calls.push(PublicationCall::Persist(proof.clone()));
        Ok(())
    }
}

#[tokio::test]
async fn prepared_publication_requires_both_exact_fences_in_order() {
    let fixture = recording_fixture();
    let proof = ActiveProof::new(&fixture.head, 9, fixture.leaves).unwrap();
    let mut store = RecordingPublication {
        calls: Vec::new(),
        matched_head: 1,
        matched_agent: 1,
    };
    let expected = [
        PublicationCall::Head(fixture.head.clone()),
        PublicationCall::Agent("agt_fixture".into(), 9, fixture.head.clone()),
        PublicationCall::Persist(proof.clone()),
    ];

    publish_with_store(&mut store, &fixture.agent, &proof)
        .await
        .unwrap();
    assert_eq!(store.calls, expected);

    for unmatched in [0, 2] {
        store.calls.clear();
        store.matched_head = unmatched;
        let result = publish_with_store(&mut store, &fixture.agent, &proof).await;
        assert!(matches!(
            result,
            Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
        ));
        assert_eq!(store.calls, expected[..1]);

        store.calls.clear();
        store.matched_head = 1;
        store.matched_agent = unmatched;
        let result = publish_with_store(&mut store, &fixture.agent, &proof).await;
        assert!(matches!(
            result,
            Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
        ));
        assert_eq!(store.calls, expected[..2]);
    }

    store.calls.clear();
    let mut too_wide = fixture.agent;
    too_wide.revision = 9_223_372_036_854_775_808;
    let result = publish_with_store(&mut store, &too_wide, &proof).await;
    assert!(matches!(
        result,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(store.calls, expected[..1]);
}

#[derive(Debug, PartialEq, Eq)]
enum CurrentCall {
    Agent(String),
    Head,
    Projection,
    Preceding(i64),
}

struct RecordingCurrent {
    calls: Vec<CurrentCall>,
    fixture: RecordingPreparation,
    refuse_projection: bool,
}

impl CurrentStore for RecordingCurrent {
    async fn read_agent(
        &mut self,
        agent_id: &str,
    ) -> Result<(Document, Agent), TransactionLogError> {
        self.calls.push(CurrentCall::Agent(agent_id.into()));
        Ok((
            mongodb::bson::doc! { "_id": "agt_fixture", "revision": 9_i64 },
            self.fixture.agent.clone(),
        ))
    }

    async fn read_head(&mut self, aggregate: &Document) -> Result<Head, TransactionLogError> {
        self.calls.push(CurrentCall::Head);
        assert_eq!(
            aggregate,
            &mongodb::bson::doc! { "_id": "agt_fixture", "revision": 9_i64 }
        );
        Ok(self.fixture.head.clone())
    }

    async fn validate_projection(
        &mut self,
        agent_id: &str,
        agent: &Agent,
        head: &Head,
    ) -> Result<(), TransactionLogError> {
        self.calls.push(CurrentCall::Projection);
        assert_eq!(agent_id, "agt_fixture");
        assert_eq!(agent, &self.fixture.agent);
        assert_eq!(head, &self.fixture.head);
        if self.refuse_projection {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }

    async fn validate_preceding(
        &mut self,
        head: &Head,
        ordinal: i64,
    ) -> Result<(), TransactionLogError> {
        self.calls.push(CurrentCall::Preceding(ordinal));
        assert_eq!(head, &self.fixture.head);
        Ok(())
    }
}

#[tokio::test]
async fn current_state_checks_projection_before_the_exact_preceding_seal() {
    let mut store = RecordingCurrent {
        calls: Vec::new(),
        fixture: recording_fixture(),
        refuse_projection: false,
    };
    let expected = [
        CurrentCall::Agent("agt_fixture".into()),
        CurrentCall::Head,
        CurrentCall::Projection,
        CurrentCall::Preceding(2),
    ];

    let (_, first) = current_with_store(&mut store, "agt_fixture").await.unwrap();
    assert_eq!(first.active_ordinal, 0);
    assert_eq!(store.calls, expected[..3]);

    store.calls.clear();
    store.fixture.head.active_ordinal = 3;
    let (agent, head) = current_with_store(&mut store, "agt_fixture").await.unwrap();
    assert_eq!(agent, store.fixture.agent);
    assert_eq!(head, store.fixture.head);
    assert_eq!(store.calls, expected);

    store.calls.clear();
    store.refuse_projection = true;
    let result = current_with_store(&mut store, "agt_fixture").await;
    assert!(matches!(
        result,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    ));
    assert_eq!(store.calls, expected[..3]);
}

struct RecordingRows {
    rows: std::collections::VecDeque<RawDocumentBuf>,
    reads: usize,
}

impl TailRows for RecordingRows {
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.reads += 1;
        Ok(self.rows.pop_front())
    }
}

fn original_tail_row(agent: &Agent, sequence: u64, kind: AgentLogKind) -> RawDocumentBuf {
    let row = cma_core_store::agent_log_codec::log_document(&AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: sequence,
        appended_at: "2026-09-05T00:30:01Z".into(),
        kind,
    })
    .unwrap();
    RawDocumentBuf::try_from(row).unwrap()
}

#[tokio::test]
async fn tail_scan_checks_every_original_bson_row_and_completion() {
    let fixture = recording_fixture();
    let agent = fixture.agent;
    let mut head = fixture.head;
    head.last_seq = 2;
    let first = original_tail_row(
        &agent,
        1,
        AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    );
    let second = original_tail_row(&agent, 2, AgentLogKind::Deleted);
    head.active_bytes = i64::try_from(first.as_bytes().len() + second.as_bytes().len()).unwrap();

    let mut rows = RecordingRows {
        rows: [first.clone(), second.clone()].into(),
        reads: 0,
    };
    let leaves = collect_leaves(&mut rows, &agent, &head).await.unwrap();
    let mut expected = digest::leaf("agt_fixture", &head.incarnation, 1, first.as_bytes()).bytes;
    expected.extend_from_slice(
        &digest::leaf("agt_fixture", &head.incarnation, 2, second.as_bytes()).bytes,
    );
    assert_eq!(leaves, digest::binary(expected));
    assert_eq!(rows.reads, 3);

    let mut wrong_byte_total = RecordingRows {
        rows: [first.clone(), second.clone()].into(),
        reads: 0,
    };
    let mut wrong_head = head.clone();
    wrong_head.active_bytes -= 1;
    assert!(matches!(
        collect_leaves(&mut wrong_byte_total, &agent, &wrong_head).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(wrong_byte_total.reads, 3);

    let mut missing = RecordingRows {
        rows: [first].into(),
        reads: 0,
    };
    let result = collect_leaves(&mut missing, &agent, &head).await;
    assert!(matches!(
        result,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(missing.reads, 2);

    let foreign_creation = original_tail_row(
        &agent,
        1,
        AgentLogKind::Created {
            workspace_id: layer2_core::ids::WorkspaceId("wks_other".into()),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    );
    let mut invalid = RecordingRows {
        rows: [foreign_creation, second].into(),
        reads: 0,
    };
    let result = collect_leaves(&mut invalid, &agent, &head).await;
    assert!(matches!(
        result,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(invalid.reads, 1);
}

#[test]
fn active_preparation_reads_back_only_success_or_unknown() {
    use cma_core_store::agent_log_segments::active_proof::prepare_command::rules::permits_readback;
    use cma_kit_mongo::transactions::CommitResolution;

    assert!(permits_readback::<()>(&CommitResolution::Committed));
    assert!(permits_readback(&CommitResolution::Unknown(())));
    assert!(!permits_readback(&CommitResolution::Retry(())));
    assert!(!permits_readback(&CommitResolution::Failed(())));
}

#[test]
fn stored_certificates_keep_the_original_claim_and_readiness_choices() {
    use cma_core_store::agent_log_segments::active_proof::{
        stored::grant_document,
        stored_rules::{certificate_carry, readiness, ClaimSide, Readiness},
    };
    use mongodb::bson::doc;

    let current = super::retained_decisions::agent();
    let mut claimed = current.clone();
    claimed.revision += 1;
    let carry = |enabled, claimed: &Agent| {
        certificate_carry(
            enabled,
            ClaimSide {
                conversation: &current.conversation,
                revision: current.revision,
            },
            ClaimSide {
                conversation: &claimed.conversation,
                revision: claimed.revision,
            },
            <layer2_core::sandbox::ConversationState as PartialEq>::eq,
        )
        .map(|carry| (carry.read_revision, carry.write_revision))
    };
    assert_eq!(
        carry(true, &claimed),
        Some((current.revision, current.revision + 1))
    );
    assert_eq!(carry(false, &claimed), None);
    let unchanged = claimed.conversation.clone();
    claimed.conversation.last_seq += 1;
    assert_eq!(carry(true, &claimed), None);
    claimed.conversation = unchanged;
    claimed.conversation.active_turn = Some(claimed.conversation.last_seq + 1);
    assert_eq!(carry(true, &claimed), None);

    assert!(matches!(readiness(false, None), Readiness::Ready));
    assert!(matches!(readiness(true, None), Readiness::Inspect));
    assert!(matches!(readiness(true, Some(0)), Readiness::Ready));
    assert!(matches!(readiness(true, Some(2)), Readiness::Migrate));
    assert_eq!(
        grant_document("fixture"),
        doc! {"privileges":[{"resource":{"db":"fixture","collection":"agent_log_active_proofs_v1"},
        "actions":["find","insert","update","remove","listIndexes"]}]}
    );
}
