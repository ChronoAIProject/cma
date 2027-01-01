use super::{
    scripted_peer::{batch, Peer},
    retained_decisions::agent,
};
use cma_core_store::{
    agent_log_segments::{digest, Head, MIGRATION, READER},
    segment_response::{IndexedCapture, LegacyHead, ReadObservation, ReadPort, ResponseReader},
};
use layer2_core::{
    sandbox::{
        agent_io::CommandOutputBinding,
        agent_output_index::{
            AgentOutputChange, AgentOutputTotals, AgentToolOutputState, AgentTurnOutputIndex,
        },
        store::{AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentLogTurnFacts, AgentUpdateOutcome,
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
        _: &mut SessionCursor<Document>,
        _: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        unreachable!()
    }
    fn complete(&mut self) {
        unreachable!()
    }
}

/// The certified reads of one captured turn. Each read is recorded with its exact key.
struct Port {
    client: Client,
    agents: Collection<Document>,
    agent: Agent,
    checkpoint: Bson,
    reads: Arc<Mutex<Vec<String>>>,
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
        unreachable!()
    }
    fn bounded_response_reads(&self) -> bool {
        unreachable!()
    }
    fn bounded_log_enabled(&self, _: &AgentId) -> bool {
        unreachable!()
    }
    fn observe_read(&self, _: &str) -> Unused {
        unreachable!()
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
        Ok(Captured(Head {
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
        }))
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
    async fn tool_evidence(
        &self,
        _: &Head,
        key: &str,
        _: &mut ClientSession,
    ) -> Result<Option<AgentToolOutputState>, SandboxStoreError> {
        self.read(format!("tool {key}"));
        Ok(Some(tool()))
    }
    async fn turn_evidence(
        &self,
        _: &Head,
        key: &str,
        _: &mut ClientSession,
    ) -> Result<Option<Box<AgentLogTurnFacts>>, SandboxStoreError> {
        self.read(format!("turn {key}"));
        Ok(Some(Box::new(super::segment_indexed_turn::facts())))
    }
    async fn turn_output_evidence(
        &self,
        _: &Head,
        key: &str,
        _: &mut ClientSession,
    ) -> Result<Option<AgentTurnOutputIndex>, SandboxStoreError> {
        self.read(format!("index {key}"));
        Ok(Some(AgentTurnOutputIndex {
            agent_id: self.agent.id.clone(),
            turn_sequence: 5,
            through_sequence: 7,
            changes: 0,
            totals: AgentOutputTotals::default(),
        }))
    }
    fn output_change(
        &self,
        _: &Head,
        _: &str,
        _: Document,
    ) -> Result<Option<AgentOutputChange>, SandboxStoreError> {
        unreachable!()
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

#[tokio::test]
async fn the_indexed_reader_port_forwards_each_read_unchanged() {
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
        agent: current.clone(),
        checkpoint,
        reads: reads.clone(),
    };
    let mut reader = ResponseReader(port)
        .agent_output_reader(&current, Some(5))
        .await
        .unwrap()
        .unwrap();
    let taken = || std::mem::take(&mut *reads.lock().unwrap());
    assert_eq!(taken(), ["turn 5", "index 5", "points [5, 8]"]);

    // The call names the key. Another call than the stored one is refused.
    assert_eq!(reader.tool("call-1").await, Ok(tool()));
    assert!(matches!(
        reader.tool("call-22").await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(taken(), ["tool 5:6:call-1", "tool 5:7:call-22"]);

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
