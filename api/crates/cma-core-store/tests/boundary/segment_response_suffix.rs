use cma_core_store::segment_response_suffix::rules::{
    append_encoded_size, suffix_admission, suffix_range, within_budget, SuffixAdmission,
    SuffixRange,
};
use cma_core_store::segment_response_window::rules::response_window_end as suffix_boundary;

#[test]
fn suffix_requires_a_same_agent_tail_and_later_head() {
    use SuffixAdmission::{Conflict, Extend, Skip};
    assert_eq!(
        suffix_admission(false, Some(7), Some(("agt", 9, "tail")), 10, "agt", 11),
        Skip
    );
    assert_eq!(
        suffix_admission::<&str>(true, Some(7), None, 10, "agt", 11),
        Skip
    );
    assert_eq!(
        suffix_admission(true, None, Some(("agt", 9, "tail")), 10, "agt", 11),
        Skip
    );
    assert_eq!(
        suffix_admission(true, Some(7), Some(("agt", 9, "tail")), 10, "agt", 11),
        Extend {
            turn: 7,
            after: 8,
            tail: "tail"
        }
    );
    for (turn, owner, sequence, head) in [
        (0, "agt", 9, 11),
        (7, "other", 9, 11),
        (7, "agt", 6, 11),
        (7, "agt", 11, 12),
        (7, "agt", 9, 10),
        (7, "agt", 9, 9),
    ] {
        assert_eq!(
            suffix_admission(
                true,
                Some(turn),
                Some((owner, sequence, "tail")),
                10,
                "agt",
                head
            ),
            Conflict
        );
    }
}

#[test]
fn next_turn_lookup_stays_inside_the_certified_budget() {
    use SuffixRange::{Closed, Fallback, Lookup};
    assert_eq!(suffix_range(7, 8, true, 20, 2), Closed(8));
    assert_eq!(suffix_range(7, 7, true, 20, 2), Lookup(9));
    assert_eq!(suffix_range(7, 9, false, 9, 4), Lookup(9));
    assert_eq!(suffix_range(7, 10, false, 12, 2), Fallback);
    assert_eq!(
        suffix_range(u64::MAX - 1, u64::MAX, false, u64::MAX, 5),
        Lookup(u64::MAX)
    );
}

#[test]
fn absence_in_a_partial_lookup_cannot_end_the_response() {
    assert_eq!(suffix_boundary(None, 9, 10), None);
    assert_eq!(suffix_boundary(None, 9, 9), Some(9));
    assert_eq!(suffix_boundary(Some(8), 9, 10), Some(8));
}

#[test]
fn both_output_budgets_include_the_exact_limit() {
    assert!(within_budget(20, 1024, 20, 1024));
    assert!(!within_budget(21, 1024, 20, 1024));
    assert!(!within_budget(20, 1025, 20, 1024));
}

#[test]
fn encoded_row_size_saturates_without_wrapping() {
    assert_eq!(append_encoded_size(7, 9), 16);
    assert_eq!(append_encoded_size(usize::MAX - 1, 3), usize::MAX);
    assert_eq!(append_encoded_size(usize::MAX, usize::MAX), usize::MAX);
}

#[tokio::test]
async fn a_suffix_reads_the_next_turn_and_then_its_own_interval() {
    use super::{
        scripted_peer::{batch, Peer},
        retained_decisions::agent,
    };
    use cma_core_store::{
        agent_log_codec::log_document,
        agent_log_segments::Head,
        segment_response::{IndexedCapture, LegacyHead, ReadObservation, ReadPort, ResponseReader},
    };
    use layer2_core::{
        sandbox::{
            agent_io::CommandOutputBinding,
            agent_output_index::{AgentOutputChange, AgentToolOutputState, AgentTurnOutputIndex},
            store::{AgentResponseLogWindow, SandboxStoreError},
            Agent, AgentLogEntry, AgentLogKind, AgentLogTurnFacts,
        },
        AgentId,
    };
    use mongodb::{
        bson::{doc, Bson, Document},
        Client, ClientSession, Collection, SessionCursor,
    };
    use std::sync::{Arc, Mutex};

    struct CertifiedHead(u64);
    impl LegacyHead for CertifiedHead {
        fn last_seq(&self) -> u64 {
            self.0
        }
        fn has_integrity_proof(&self) -> bool {
            true
        }
    }
    struct NoIndex;
    impl IndexedCapture for NoIndex {
        fn active_head(&self) -> &Head {
            unreachable!()
        }
        fn through(&self) -> u64 {
            unreachable!()
        }
    }
    struct Observation(Arc<Mutex<Vec<String>>>);
    impl ReadObservation for Observation {
        async fn next(
            &mut self,
            cursor: &mut SessionCursor<Document>,
            session: &mut ClientSession,
        ) -> mongodb::error::Result<Option<Document>> {
            cursor.next(session).await.transpose()
        }
        fn complete(&mut self) {
            self.0.lock().unwrap().push("complete".into());
        }
    }
    struct Port {
        client: Client,
        log: Collection<Document>,
        agent: Agent,
        rows: Vec<AgentLogEntry>,
        steps: Arc<Mutex<Vec<String>>>,
    }
    impl Port {
        fn step(&self, text: String) {
            self.steps.lock().unwrap().push(text);
        }
    }
    // Only the operations of a suffix read are supplied.
    impl ReadPort for Port {
        type LegacyHead = CertifiedHead;
        type IndexedCapture = NoIndex;
        type Observation = Observation;

        fn client(&self) -> &Client {
            &self.client
        }
        fn agent_log(&self) -> &Collection<Document> {
            &self.log
        }
        fn bounded_response_reads(&self) -> bool {
            true
        }
        fn observe_read(&self, collection: &str) -> Observation {
            self.step(format!("observe {collection}"));
            Observation(self.steps.clone())
        }
        fn log_document(&self, entry: &AgentLogEntry) -> Result<Document, SandboxStoreError> {
            log_document(entry)
        }
        async fn response_head(
            &self,
            agent: &AgentId,
            _: &mut ClientSession,
        ) -> Result<(CertifiedHead, Agent), SandboxStoreError> {
            assert_eq!(agent, &self.agent.id);
            self.step("head".into());
            let last = self.agent.conversation.last_seq;
            Ok((CertifiedHead(last), self.agent.clone()))
        }
        async fn read_bounded(
            &self,
            agent: &AgentId,
            after: u64,
            through: u64,
            _: &CertifiedHead,
            _: &mut ClientSession,
            _: usize,
        ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
            assert_eq!(agent, &self.agent.id);
            self.step(format!("read {after}..={through}"));
            let inside = |row: &&AgentLogEntry| row.seq > after && row.seq <= through;
            Ok(Some(self.rows.iter().filter(inside).cloned().collect()))
        }

        fn agents(&self) -> &Collection<Document> {
            unreachable!()
        }
        fn evidence(&self) -> &Collection<Document> {
            unreachable!()
        }
        fn bounded_log_enabled(&self, _: &AgentId) -> bool {
            unreachable!()
        }
        fn read_agent(&self, _: &Document) -> Result<Agent, SandboxStoreError> {
            unreachable!()
        }
        fn take_message_checkpoint(&self, _: &mut Document) -> Option<Bson> {
            unreachable!()
        }
        async fn verify_command_at(
            &self,
            _: &CommandOutputBinding,
            _: &CertifiedHead,
            _: &mut ClientSession,
        ) -> Result<(), SandboxStoreError> {
            unreachable!()
        }
        async fn capture(
            &self,
            _: &Agent,
            _: &mut ClientSession,
        ) -> Result<NoIndex, SandboxStoreError> {
            unreachable!()
        }
        fn validate_snapshot(
            &self,
            _: &NoIndex,
            _: &ClientSession,
        ) -> Result<(), SandboxStoreError> {
            unreachable!()
        }
        async fn points(
            &self,
            _: &NoIndex,
            _: &[u64],
            _: &mut ClientSession,
        ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
            unreachable!()
        }
        async fn tool_evidence(
            &self,
            _: &Head,
            _: &str,
            _: &mut ClientSession,
        ) -> Result<Option<AgentToolOutputState>, SandboxStoreError> {
            unreachable!()
        }
        async fn turn_evidence(
            &self,
            _: &Head,
            _: &str,
            _: &mut ClientSession,
        ) -> Result<Option<Box<AgentLogTurnFacts>>, SandboxStoreError> {
            unreachable!()
        }
        async fn turn_output_evidence(
            &self,
            _: &Head,
            _: &str,
            _: &mut ClientSession,
        ) -> Result<Option<AgentTurnOutputIndex>, SandboxStoreError> {
            unreachable!()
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

    let mut current = agent();
    current.conversation.last_seq = 9;
    let id = current.id.clone();
    let entry = |seq, kind| AgentLogEntry {
        agent_id: id.clone(),
        seq,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind,
    };
    let started = |turn| AgentLogKind::TurnStarted {
        turn_sequence: turn,
        model: None,
        origin_key: None,
    };
    let rows = vec![
        entry(4, started(4)),
        entry(5, AgentLogKind::Deleted),
        entry(6, AgentLogKind::Deleted),
        entry(7, AgentLogKind::TurnCompleted { turn_sequence: 4 }),
        entry(8, started(8)),
        entry(9, AgentLogKind::Deleted),
    ];
    let previous = AgentResponseLogWindow {
        through: 6,
        turn_sequence: Some(4),
        entries: rows[..2].to_vec(),
    };
    let window = |through: usize| AgentResponseLogWindow {
        through: 9,
        turn_sequence: Some(4),
        entries: rows[..through - 3].to_vec(),
    };
    let boundary = ["head", "observe agent_log"].map(String::from).to_vec();
    let read = |through: u64| {
        let mut steps = boundary.clone();
        steps.extend(["complete".into(), format!("read 4..={through}")]);
        steps
    };
    for (next_turn, expected, steps) in [
        (vec![doc! {"seq": 8_i64}], Ok(Some(window(8))), read(8)),
        (vec![], Ok(Some(window(9))), read(9)),
        (
            vec![doc! {"seq": 12_i64}],
            Err(SandboxStoreError::SequenceConflict),
            boundary.clone(),
        ),
    ] {
        let peer = Peer::start([batch("agent_log", next_turn)]).await;
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let reader = ResponseReader(Port {
            client: peer.client.clone(),
            log: peer.client.database("peer").collection("agent_log"),
            agent: current.clone(),
            rows: rows.clone(),
            steps: recorded.clone(),
        });
        let actual = reader.agent_response_log_suffix(&current, &previous).await;
        match (actual, expected) {
            (Ok(Some(actual)), Ok(Some(expected))) => {
                assert_eq!(actual.through, expected.through);
                assert_eq!(actual.turn_sequence, expected.turn_sequence);
                assert_eq!(actual.entries, expected.entries);
            }
            (Err(actual), Err(expected)) => assert_eq!(actual, expected),
            _ => panic!("unexpected suffix result"),
        }
        assert_eq!(*recorded.lock().unwrap(), steps);
        let commands = peer.commands();
        let [command] = commands.as_slice() else {
            panic!("expected one boundary read, got {commands:?}");
        };
        assert_eq!(command.get_str("find").unwrap(), "agent_log");
        assert_eq!(
            command.get_document("filter").unwrap(),
            &doc! {
                "agent_id": id.as_str(),
                "seq": {"$gt": 5_i64, "$lte": 9_i64},
                "record.kind.type": "turn_started",
            }
        );
        assert_eq!(command.get_str("hint").unwrap(), "agent_log_sequence");
        assert_eq!(command.get_document("sort").unwrap(), &doc! {"seq": 1});
        assert_eq!(
            command.get_document("projection").unwrap(),
            &doc! {"_id": 0, "seq": 1}
        );
        assert_eq!(command.get_i64("limit").unwrap(), 1);
        assert_eq!(
            command.get_document("readConcern").unwrap(),
            &doc! {"level": "snapshot"}
        );
        assert!(command.contains_key("lsid"));
    }
}
