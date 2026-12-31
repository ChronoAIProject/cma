use super::{
    mongo_peer::{batch, Peer},
    retained_decisions::agent,
};
use cma_core_store::segment_response_suffix::rules::{
    append_encoded_size, suffix_admission, suffix_range, within_budget, SuffixAdmission,
    SuffixRange,
};
use cma_core_store::segment_response_window::rules::response_window_end as suffix_boundary;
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

struct CertifiedHead {
    last: u64,
    proof: bool,
}
impl LegacyHead for CertifiedHead {
    fn last_seq(&self) -> u64 {
        self.last
    }
    fn has_integrity_proof(&self) -> bool {
        self.proof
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
    proof: bool,
    /// Without rows the reader reports that the interval is beyond its own budget.
    rows: Option<Vec<AgentLogEntry>>,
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
        let head = CertifiedHead {
            last: self.agent.conversation.last_seq,
            proof: self.proof,
        };
        Ok((head, self.agent.clone()))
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
        Ok(self
            .rows
            .as_ref()
            .map(|rows| rows.iter().filter(inside).cloned().collect()))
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
    fn validate_snapshot(&self, _: &NoIndex, _: &ClientSession) -> Result<(), SandboxStoreError> {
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

const TAIL_CHANGED: &str = "retained output boundary changed";

/// The Agent of the fixture with a bound conversation and the given log head.
fn at_head(last_seq: u64) -> Agent {
    let mut agent = agent();
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.last_seq = last_seq;
    agent
}

fn entry(seq: u64, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent().id,
        seq,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind,
    }
}

fn started(turn: u64) -> AgentLogKind {
    AgentLogKind::TurnStarted {
        turn_sequence: turn,
        model: None,
        origin_key: None,
    }
}

fn message(bytes: usize) -> AgentLogKind {
    AgentLogKind::AgentMessage {
        content: "a".repeat(bytes),
    }
}

/// The window of turn 4 that the caller already holds.
fn held(entries: &[AgentLogEntry]) -> AgentResponseLogWindow {
    AgentResponseLogWindow {
        through: entries.last().unwrap().seq,
        turn_sequence: Some(4),
        entries: entries.to_vec(),
    }
}

type Steps = Arc<Mutex<Vec<String>>>;

fn reader(
    peer: &Peer,
    captured: &Agent,
    proof: bool,
    rows: Option<Vec<AgentLogEntry>>,
) -> (ResponseReader<Port>, Steps) {
    let steps = Steps::default();
    let port = Port {
        client: peer.client.clone(),
        log: peer.client.database("peer").collection("agent_log"),
        agent: captured.clone(),
        proof,
        rows,
        steps: steps.clone(),
    };
    (ResponseReader(port), steps)
}

#[tokio::test]
async fn a_head_without_proof_gives_no_suffix() {
    let current = at_head(9);
    let rows = [entry(4, started(4)), entry(5, AgentLogKind::Deleted)];
    for (captured, expected) in [
        (at_head(9), Ok(true)),
        // Without proof a later head cannot show that it only continues the captured one.
        (at_head(10), Err(SandboxStoreError::SequenceConflict)),
    ] {
        let peer = Peer::start([]).await;
        let (reader, steps) = reader(&peer, &captured, false, Some(rows.to_vec()));
        let actual = reader
            .agent_response_log_suffix(&current, &held(&rows))
            .await;
        assert_eq!(actual.map(|window| window.is_none()), expected);
        assert_eq!(*steps.lock().unwrap(), ["head"]);
        assert!(peer.commands().is_empty());
    }
}

#[tokio::test]
async fn a_changed_boundary_row_is_corrupt() {
    let current = at_head(6);
    let rows = [
        entry(4, started(4)),
        entry(5, message(3)),
        entry(6, message(2)),
    ];
    let previous = held(&rows[..2]);
    let mut later = entry(5, message(3));
    later.appended_at = "2026-09-05T00:00:02Z".into();
    let corrupt = || Err(SandboxStoreError::Corrupt(TAIL_CHANGED.into()));

    for (stored, expected) in [
        (rows.to_vec(), Ok(Some(3))),
        (
            vec![rows[0].clone(), later.clone(), rows[2].clone()],
            corrupt(),
        ),
        (vec![rows[0].clone(), rows[2].clone()], corrupt()),
        (vec![], corrupt()),
    ] {
        let peer = Peer::start([batch("agent_log", [])]).await;
        let (reader, steps) = reader(&peer, &current, true, Some(stored));
        let actual = reader.agent_response_log_suffix(&current, &previous).await;
        let entries = actual.map(|window| window.map(|window| window.entries.len()));
        assert_eq!(entries, expected);
        assert_eq!(
            *steps.lock().unwrap(),
            ["head", "observe agent_log", "complete", "read 4..=6"]
        );
        assert_eq!(peer.commands().len(), 1);
    }

    // A later head reads the boundary row alone, before it judges the new rows.
    let mut advanced = at_head(7);
    advanced.revision += 1;
    let new = entry(7, message(1));
    for (boundary, expected, steps) in [
        (
            rows[1].clone(),
            SandboxStoreError::CaptureAdvanced,
            vec!["head", "read 4..=5", "read 6..=7"],
        ),
        (
            later,
            SandboxStoreError::Corrupt(TAIL_CHANGED.into()),
            vec!["head", "read 4..=5"],
        ),
    ] {
        let peer = Peer::start([]).await;
        let stored = vec![rows[0].clone(), boundary, rows[2].clone(), new.clone()];
        let (reader, recorded) = reader(&peer, &advanced, true, Some(stored));
        let actual = reader.agent_response_log_suffix(&current, &previous).await;
        assert_eq!(actual.err(), Some(expected));
        assert_eq!(*recorded.lock().unwrap(), steps);
        assert!(peer.commands().is_empty());
    }
}

#[tokio::test]
async fn a_suffix_beyond_a_budget_is_not_returned() {
    const MAX_BYTES: usize = 4 * 1024 * 1024;
    let size = |entry: &AgentLogEntry| log_document(entry).unwrap().to_vec().unwrap().len();
    let read = |through: u64| {
        ["head", "observe agent_log", "complete"]
            .map(String::from)
            .into_iter()
            .chain([format!("read 4..={through}")])
            .collect::<Vec<_>>()
    };

    // The retained rows count too: each part alone is within the byte budget.
    let retained = [entry(4, started(4)), entry(5, message(3 * 1024 * 1024))];
    let used = retained.iter().map(size).sum::<usize>() + size(&entry(6, message(0)));
    let filled = |extra: usize| {
        let mut rows = retained.to_vec();
        rows.push(entry(6, message(MAX_BYTES - used + extra)));
        rows
    };
    let exact = filled(0);
    assert_eq!(exact.iter().map(size).sum::<usize>(), MAX_BYTES);
    // The turn starts at 4, so its 200th row is 203.
    let long = (5..=204).map(|seq| entry(seq, AgentLogKind::Deleted));
    let long = [entry(4, started(4))].into_iter().chain(long);
    let long = long.collect::<Vec<_>>();
    let partial = read(0)[..3].to_vec();

    for (last, stored, expected, steps) in [
        (6, Some(exact), Some(3), read(6)),
        (6, Some(filled(1)), None, read(6)),
        (6, None, None, read(6)),
        (203, Some(long.clone()), Some(200), read(203)),
        (204, Some(long.clone()), None, partial),
    ] {
        let current = at_head(last);
        let previous = held(if last == 6 { &retained } else { &long[..2] });
        let peer = Peer::start([batch("agent_log", [])]).await;
        let (reader, recorded) = reader(&peer, &current, true, stored);
        let actual = reader.agent_response_log_suffix(&current, &previous).await;
        let entries = actual.unwrap().map(|window| window.entries.len());
        assert_eq!(entries, expected, "head {last}");
        assert_eq!(*recorded.lock().unwrap(), steps);
        let commands = peer.commands();
        let filter = commands[0].get_document("filter").unwrap();
        let bound = last.min(203) as i64;
        assert_eq!(
            filter.get_document("seq").unwrap(),
            &doc! {"$gt": 5_i64, "$lte": bound}
        );
    }
}

#[tokio::test]
async fn a_suffix_reads_the_next_turn_and_then_its_own_interval() {
    let current = at_head(9);
    let id = current.id.clone();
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
        let (reader, recorded) = reader(&peer, &current, true, Some(rows.clone()));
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
