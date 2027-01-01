use super::{
    mongo_peer::{batch, Peer},
    retained_decisions::agent,
};
use cma_core_store::{
    agent_log_segments::{
        digest, evidence::EvidenceRecord, projection_output::fold, Head, MIGRATION, READER,
    },
    segment_response::{IndexedCapture, LegacyHead, ReadObservation, ReadPort, ResponseReader},
};
use layer2_core::{
    sandbox::{
        agent_io::CommandOutputBinding,
        agent_output_index::{
            AgentOutputTool, AgentOutputTotals, AgentToolOutputState, AgentTurnOutputIndex,
        },
        store::{AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentUpdateOutcome,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, serialize_to_bson, Bson, Document},
    Client, ClientSession, Collection, SessionCursor,
};
use std::sync::{Arc, Mutex};

struct Captured(Head);

impl IndexedCapture for Captured {
    fn active_head(&self) -> &Head {
        &self.0
    }
    fn through(&self) -> u64 {
        9
    }
}

struct Unused;

impl LegacyHead for Unused {
    fn last_seq(&self) -> u64 {
        unreachable!()
    }
    fn has_integrity_proof(&self) -> bool {
        unreachable!()
    }
}

impl ReadObservation for Unused {
    async fn next(
        &mut self,
        cursor: &mut SessionCursor<Document>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        cursor.next(session).await.transpose()
    }
    fn complete(&mut self) {}
}

/// The head that every read of these tests is bound to.
fn captured(agent: &Agent) -> Head {
    Head {
        agent_id: agent.id.to_string(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 9,
        active_count: 9,
        active_bytes: 108,
        previous_seal: Some(digest::binary(Vec::new())),
        lifetime_count: 9,
        lifetime_bytes: 108,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 9,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

/// The certified reads of one captured turn. Each read is recorded with its exact key.
struct Port {
    client: Client,
    agents: Collection<Document>,
    evidence: Collection<Document>,
    agent: Agent,
    index: AgentTurnOutputIndex,
    checkpoint: Bson,
    reads: Arc<Mutex<Vec<String>>>,
    confused: Option<&'static str>,
}

impl Port {
    fn read(&self, text: String) {
        self.reads.lock().unwrap().push(text);
    }
    fn entry(&self, seq: u64) -> AgentLogEntry {
        AgentLogEntry {
            agent_id: self.agent.id.clone(),
            seq,
            appended_at: super::segment_indexed_turn::AT.into(),
            kind: AgentLogKind::TurnStarted {
                turn_sequence: seq,
                origin_key: None,
                model: Some("fixture-model".into()),
            },
        }
    }
}

impl ReadPort for Port {
    type LegacyHead = Unused;
    type IndexedCapture = Captured;
    type Observation = Unused;

    fn client(&self) -> &Client {
        &self.client
    }
    fn agents(&self) -> &Collection<Document> {
        &self.agents
    }
    fn agent_log(&self) -> &Collection<Document> {
        unreachable!()
    }
    fn evidence(&self) -> &Collection<Document> {
        &self.evidence
    }
    fn bounded_response_reads(&self) -> bool {
        unreachable!()
    }
    fn bounded_log_enabled(&self, _: &AgentId) -> bool {
        unreachable!()
    }
    fn observe_read(&self, collection: &str) -> Unused {
        self.read(format!("observe {collection}"));
        Unused
    }
    fn read_agent(&self, _: &Document) -> Result<Agent, SandboxStoreError> {
        Ok(self.agent.clone())
    }
    fn log_document(&self, _: &AgentLogEntry) -> Result<Document, SandboxStoreError> {
        unreachable!()
    }
    fn take_message_checkpoint(&self, _: &mut Document) -> Option<Bson> {
        Some(self.checkpoint.clone())
    }
    async fn response_head(
        &self,
        _: &AgentId,
        _: &mut ClientSession,
    ) -> Result<(Unused, Agent), SandboxStoreError> {
        unreachable!()
    }
    async fn read_bounded(
        &self,
        _: &AgentId,
        _: u64,
        _: u64,
        _: &Unused,
        _: &mut ClientSession,
        _: usize,
    ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
        unreachable!()
    }
    async fn verify_command_at(
        &self,
        _: &CommandOutputBinding,
        _: &Unused,
        _: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        unreachable!()
    }
    async fn capture(
        &self,
        agent: &Agent,
        _: &mut ClientSession,
    ) -> Result<Captured, SandboxStoreError> {
        Ok(Captured(captured(agent)))
    }
    fn validate_snapshot(&self, _: &Captured, _: &ClientSession) -> Result<(), SandboxStoreError> {
        Ok(())
    }
    async fn points(
        &self,
        _: &Captured,
        sequences: &[u64],
        _: &mut ClientSession,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.read(format!("points {sequences:?}"));
        Ok(sequences.iter().map(|seq| self.entry(*seq)).collect())
    }
    async fn evidence_record(
        &self,
        _: &Head,
        kind: &'static str,
        key: &str,
        _: &mut ClientSession,
    ) -> Result<Option<EvidenceRecord>, SandboxStoreError> {
        self.read(format!("{kind} {key}"));
        if self.confused == Some(kind) {
            return Ok(Some(EvidenceRecord::Operation {
                operation_sequence: 5,
                sequence: 6,
            }));
        }
        Ok(Some(match kind {
            "tool_output" => EvidenceRecord::ToolOutput { tool: tool() },
            "turn" => EvidenceRecord::Turn {
                facts: Box::new(super::segment_indexed_turn::facts()),
            },
            "turn_output" => EvidenceRecord::TurnOutput {
                index: self.index.clone(),
            },
            _ => unreachable!(),
        }))
    }
}

fn tool() -> AgentToolOutputState {
    AgentToolOutputState {
        call_id: "call-1".into(),
        turn_sequence: 5,
        item_ordinal: 0,
        start_sequence: 6,
        output_sequence: None,
        terminal_sequence: None,
    }
}

/// The port of an Agent in turn 5. One kind of evidence may answer with a record of another kind.
async fn prepared(confused: Option<&'static str>) -> (Port, Agent, Arc<Mutex<Vec<String>>>, Peer) {
    let mut current = agent();
    current.conversation.last_seq = 9;
    current.conversation.active_turn = Some(5);
    let mut checkpoint = serialize_to_bson(&AgentMessageCheckpoint {
        version: 1,
        update_id: "93111111-1111-4111-8111-111111111112".into(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: "conversation".into(),
        runtime_generation: 4,
        active_turn: Some(5),
        after_seq: 9,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: None,
    })
    .unwrap();
    let assembly = checkpoint
        .as_document_mut()
        .unwrap()
        .get_document_mut("assembly")
        .unwrap();
    assembly.insert("content", "published text");
    assembly.insert("text_published", true);

    let row = doc! {
        "_id": current.id.as_str(), "document_schema_version": 2_i64,
        "agent_log_format": "segmented_v1", "agent_log_incarnation": "a".repeat(64),
        "agent_log_head_revision": 1_i64,
    };
    let peer = Peer::start([batch("agents", [row])]).await;
    let reads = Arc::new(Mutex::new(Vec::new()));
    let port = Port {
        client: peer.client.clone(),
        agents: peer.client.database("peer").collection("agents"),
        evidence: peer.client.database("peer").collection("evidence"),
        agent: current.clone(),
        index: AgentTurnOutputIndex {
            agent_id: current.id.clone(),
            turn_sequence: 5,
            through_sequence: 7,
            changes: 0,
            totals: AgentOutputTotals::default(),
        },
        checkpoint,
        reads: reads.clone(),
        confused,
    };
    (port, current, reads, peer)
}

#[tokio::test]
async fn the_indexed_reader_port_forwards_each_read_unchanged() {
    let (port, current, reads, _peer) = prepared(None).await;
    let mut reader = ResponseReader(port)
        .agent_output_reader(&current, Some(5))
        .await
        .unwrap()
        .unwrap();
    let taken = || std::mem::take(&mut *reads.lock().unwrap());
    assert_eq!(taken(), ["turn 5", "turn_output 5", "points [5, 8]"]);

    // The call names the key. Another call than the stored one is refused.
    assert_eq!(reader.tool("call-1").await, Ok(tool()));
    assert!(matches!(
        reader.tool("call-22").await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(
        taken(),
        ["tool_output 5:6:call-1", "tool_output 5:7:call-22"]
    );

    let sequences = |rows: Vec<AgentLogEntry>| rows.iter().map(|row| row.seq).collect::<Vec<_>>();
    assert_eq!(sequences(reader.points(&[6, 3]).await.unwrap()), [6, 3]);
    assert_eq!(sequences(reader.source_page(5, 1).await.unwrap()), [6]);
    assert_eq!(sequences(reader.source_page(5, 9).await.unwrap()), [6, 7]);
    assert_eq!(taken(), ["points [6, 3]", "points [6]", "points [6, 7]"]);
    assert!(reader.source_page(7, 9).await.unwrap().is_empty());
    assert_eq!(
        reader.source_page(5, 0).await,
        Err(SandboxStoreError::InvalidPage)
    );

    assert!(reader.changes(0, 8).await.unwrap().is_empty());
    for (from, limit) in [(0, 0), (0, 9), (1, 8)] {
        assert_eq!(
            reader.changes(from, limit).await,
            Err(SandboxStoreError::InvalidPage)
        );
    }
    assert_eq!(reader.open_message().await, Ok("published text".into()));
    assert!(taken().is_empty());
}

#[tokio::test]
async fn a_record_of_another_kind_is_no_evidence() {
    // The turn and its index are needed to open the reader.
    for kind in ["turn", "turn_output"] {
        let (port, current, _, _peer) = prepared(Some(kind)).await;
        let opened = ResponseReader(port).agent_output_reader(&current, Some(5));
        assert!(matches!(opened.await, Err(SandboxStoreError::Corrupt(_))));
    }
    let (port, current, _, _peer) = prepared(Some("tool_output")).await;
    let opened = ResponseReader(port).agent_output_reader(&current, Some(5));
    let mut reader = opened.await.unwrap().unwrap();
    let tool = reader.tool("call-1").await;
    assert!(matches!(tool, Err(SandboxStoreError::Corrupt(_))));
}

#[tokio::test]
async fn a_change_is_read_only_from_its_own_row() {
    let (mut port, current, reads, peer) = prepared(None).await;
    // The turn starts at 5, calls one tool at 6 and changes its mode at 7.
    let head = |last_seq| Head {
        last_seq,
        ..captured(&current)
    };
    let call = AgentLogEntry {
        kind: AgentLogKind::ToolCallStarted {
            call_id: "call-1".into(),
            title: "Read".into(),
            kind: "read".into(),
            status: "in_progress".into(),
        },
        ..port.entry(6)
    };
    let mode = AgentLogEntry {
        kind: AgentLogKind::ModeChanged {
            mode: "plan".into(),
        },
        ..port.entry(7)
    };
    let mut index = Some(AgentTurnOutputIndex::start(&port.entry(5)).unwrap());
    let rows = fold(&head(6), &mut index, &call, AgentOutputTool::Absent).unwrap();
    let row = rows[1].clone();
    assert_eq!(row.get_str("kind").unwrap(), "output_change");
    fold(&head(7), &mut index, &mode, AgentOutputTool::None).unwrap();
    port.index = index.unwrap();
    assert_eq!((port.index.through_sequence, port.index.changes), (7, 1));

    let opened = ResponseReader(port).agent_output_reader(&current, Some(5));
    let mut reader = opened.await.unwrap().unwrap();
    reads.lock().unwrap().clear();
    peer.commands();
    peer.plan([batch("evidence", [row.clone()])]);
    let changes = reader.changes(0, 8).await.unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!((changes[0].turn_sequence, changes[0].ordinal), (5, 0));
    assert_eq!(changes[0].tool, Some(tool()));
    assert_eq!(*reads.lock().unwrap(), ["observe evidence"]);
    let commands = peer.commands();
    let filter = commands[0].get_document("filter").unwrap();
    assert_eq!(filter.get_str("kind").unwrap(), "output_change");

    // A row with another key, kind or Agent is no change of this turn.
    for (field, value) in [
        ("entity_key", "5:1"),
        ("kind", "tool_output"),
        ("agent_id", "agt_other"),
    ] {
        let mut row = row.clone();
        row.insert(field, value);
        peer.plan([batch("evidence", [row])]);
        let refused = reader.changes(0, 8).await;
        assert!(
            matches!(refused, Err(SandboxStoreError::Corrupt(_))),
            "{field}"
        );
    }
}
