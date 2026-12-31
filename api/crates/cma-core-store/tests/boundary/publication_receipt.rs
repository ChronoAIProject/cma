//! What one worker publication wrote, read back at the time of its unknown commit.
use super::{
    admission_records::{collections, Known, Rows},
    control_lineage::parents,
    history_log::HistoryLog,
    mongo_peer::Peer,
    retained_decisions,
};
use cma_core_store::{
    agent_admission::records::ReusePublication,
    agent_log_segments::{log_store::SegmentLogStore, TransactionLogError},
    agent_log_storage::scan_telemetry::ScanCaller,
    agent_worker_transaction::publication_receipt::{
        confirm_publication, rules::*, PublicationReceipt, PublicationRows, WorkPublication,
    },
    sandbox_storage::event_records::event_document,
    worktrees::worktree_document,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    ids::{WorkspaceId, WorktreeId},
    sandbox::{
        store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, Sandbox, SandboxEvent,
        SandboxEventKind,
    },
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, Document, Timestamp},
    error::Error,
    ClientSession,
};

const NOW: &str = "2026-09-05T00:00:00Z";
const TIME: Timestamp = Timestamp {
    time: 70,
    increment: 3,
};
const ADOPTED: &str = "pending-worker:v1:fixture";

/// A recorded publication whose own rows stand when the peer knows them.
#[derive(Clone)]
struct Recording {
    key: &'static str,
    agent: Agent,
    logs: Vec<AgentLogEntry>,
}

impl ReusePublication for Recording {
    async fn stands<S: SegmentLogStore>(
        &self,
        store: &S,
        session: &mut ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        Known.stands(store, session).await
    }
}

impl WorkPublication for Recording {
    fn key(&self) -> &str {
        self.key
    }
    fn agent(&self) -> &Agent {
        &self.agent
    }
    fn logs(&self) -> &[AgentLogEntry] {
        &self.logs
    }
}

fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    deserialize_from_bson(row.get("record").cloned().unwrap_or(Bson::Null))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn entry(seq: u64, name: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: retained_decisions::agent().id,
        seq,
        appended_at: NOW.into(),
        kind: AgentLogKind::Created {
            workspace_id: WorkspaceId(name.into()),
            worktree_id: WorktreeId("wkt_fixture".into()),
        },
    }
}

type Receipt = PublicationReceipt<Recording>;

/// One receipt beside the stored rows and the stored log.
struct Case {
    receipt: Receipt,
    rows: Rows,
    log: Result<Vec<AgentLogEntry>, TransactionLogError>,
}

/// What a readback answered, the collections it read and the scans it asked for.
struct Seen {
    answer: Result<bool, SandboxStoreError>,
    reads: Vec<String>,
    scans: Vec<(ScanCaller, String, u64, &'static str)>,
}

fn agent_row(agent: &Agent) -> Document {
    doc! {"_id": agent.id.as_str(), "record": record_bson(agent).unwrap()}
}

fn sandbox_row(sandbox: &Sandbox) -> Document {
    doc! {"_id": sandbox.id.as_str(), "record": record_bson(sandbox).unwrap()}
}

/// A publication with every part, exactly as it is stored.
fn case() -> Case {
    let mut agent = retained_decisions::agent();
    agent.conversation.last_seq = 6;
    let sandbox = retained_decisions::sandbox();
    let worktree = parents().0;
    let event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: 9,
        appended_at: NOW.into(),
        kind: SandboxEventKind::Created,
    };
    let rows = Rows(vec![
        ("agents", agent_row(&agent)),
        ("sandboxes", sandbox_row(&sandbox)),
        ("worktrees", worktree_document(&worktree).unwrap()),
        ("sandbox_events", event_document(&event).unwrap()),
        ("known_reuse", doc! {"_id": "known"}),
    ]);
    let logs = vec![entry(5, "five"), entry(6, "six")];
    let log = [vec![entry(4, "four")], logs.clone()].concat();
    let receipt = PublicationReceipt {
        segmented: None,
        agent,
        worktree: Some(worktree),
        logs,
        event: Some(event),
        retirement_woken: false,
        sign_in_sandbox: Some(sandbox),
    };
    Case {
        receipt,
        rows,
        log: Ok(log),
    }
}

/// The same publication recorded on a segmented log under this key.
fn recorded(key: &'static str) -> Case {
    let mut case = case();
    case.receipt.segmented = Some(Recording {
        key,
        agent: case.receipt.agent.clone(),
        logs: case.receipt.logs.clone(),
    });
    case
}

impl Case {
    /// Put another row in the place of the stored one.
    fn store(mut self, name: &'static str, row: Document) -> Self {
        self.rows = self.rows.without(name);
        self.rows.0.push((name, row));
        self
    }

    fn lose(mut self, name: &'static str) -> Self {
        self.rows = self.rows.without(name);
        self
    }

    fn logged(self, log: Vec<AgentLogEntry>) -> Self {
        Self {
            log: Ok(log),
            ..self
        }
    }

    async fn confirm(self) -> Seen {
        let peer = self.rows.peer().await;
        let log = HistoryLog::new(&peer, self.log);
        let core = peer.store();
        let rows = PublicationRows {
            log: &log,
            core: &core,
            read_sandbox,
            caller: ScanCaller::UnknownCommitProof,
        };
        let answer = confirm_publication(&rows, &self.receipt, TIME).await;
        let commands = peer.sent();
        for command in &commands {
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "snapshot");
            assert_eq!(concern.get_timestamp("atClusterTime").unwrap(), TIME);
        }
        let reads = collections(&commands);
        Seen {
            answer,
            reads: reads.into_iter().map(str::to_owned).collect(),
            scans: log.scans(),
        }
    }
}

fn whole_scan() -> Vec<(ScanCaller, String, u64, &'static str)> {
    vec![(
        ScanCaller::UnknownCommitProof,
        "agt_fixture".into(),
        6,
        "snapshot",
    )]
}

#[tokio::test]
async fn a_whole_publication_is_confirmed_in_one_snapshot() {
    let seen = case().confirm().await;
    assert_eq!(seen.answer, Ok(true));
    let parts = ["agents", "sandboxes", "worktrees", "sandbox_events"];
    assert_eq!(seen.reads, parts);
    assert_eq!(seen.scans, whole_scan());
    // Parts that a publication did not write are not read.
    let mut small = case();
    small.receipt.sign_in_sandbox = None;
    small.receipt.worktree = None;
    small.receipt.event = None;
    let seen = small.confirm().await;
    assert_eq!((seen.answer, seen.scans), (Ok(true), whole_scan()));
    assert_eq!(seen.reads, ["agents"]);

    let peer = Peer::start(|command| {
        let failed = doc! {"ok": 0, "code": 2, "codeName": "BadValue", "errmsg": "no answer"};
        command.contains_key("find").then_some(failed)
    })
    .await;
    let log = HistoryLog::new(&peer, Ok(vec![]));
    let core = peer.store();
    let rows = PublicationRows {
        log: &log,
        core: &core,
        read_sandbox,
        caller: ScanCaller::UnknownCommitProof,
    };
    let failed = confirm_publication(&rows, &case().receipt, TIME).await;
    assert!(
        matches!(failed, Err(SandboxStoreError::Unavailable(text)) if text.contains("no answer"))
    );
}

#[tokio::test]
async fn the_agent_must_be_the_published_one() {
    let mut other = case().receipt.agent;
    other.revision += 1;
    for changed in [
        case().lose("agents"),
        case().store("agents", agent_row(&other)),
    ] {
        let seen = changed.confirm().await;
        assert_eq!(seen.answer, Ok(false));
        assert_eq!(seen.reads, ["agents"]);
        assert!(seen.scans.is_empty());
    }
    for (adopted, same, confirmed) in [
        (false, true, true),
        (false, false, false),
        (true, true, true),
        (true, false, true),
    ] {
        assert_eq!(agent_confirmed(adopted, same), confirmed);
    }
}

#[tokio::test]
async fn each_parent_must_be_the_published_one() {
    let mut sandbox = retained_decisions::sandbox();
    sandbox.revision += 1;
    let mut worktree = parents().0;
    worktree.branch = "cma/other".into();
    let worktree = worktree_document(&worktree).unwrap();
    let parts = ["agents", "sandboxes", "worktrees"];
    for (changed, read) in [
        (case().lose("sandboxes"), 2),
        (case().store("sandboxes", sandbox_row(&sandbox)), 2),
        (case().lose("worktrees"), 3),
        (case().store("worktrees", worktree), 3),
    ] {
        let seen = changed.confirm().await;
        assert_eq!(seen.answer, Ok(false));
        assert_eq!(seen.reads, parts[..read]);
        assert!(seen.scans.is_empty());
    }
}

#[tokio::test]
async fn a_receipt_ends_at_its_agent() {
    for last in [5, 7] {
        let mut other = case();
        other.receipt.agent.conversation.last_seq = last;
        let row = agent_row(&other.receipt.agent);
        let seen = other.store("agents", row).confirm().await;
        assert_eq!(seen.answer, Ok(false));
        assert_eq!(seen.reads, ["agents", "sandboxes", "worktrees"]);
        assert!(seen.scans.is_empty());
    }
    // Without an entry the log is still scanned, and none of its entries is compared.
    let mut silent = case();
    silent.receipt.logs = vec![];
    let seen = silent.confirm().await;
    assert_eq!((seen.answer, seen.scans), (Ok(true), whole_scan()));
    assert!(tail_reaches(None, 7) && tail_reaches(Some(7), 7));
    assert!(!tail_reaches(Some(6), 7) && !tail_reaches(Some(8), 7));
}

#[tokio::test]
async fn every_published_entry_is_found_in_the_log() {
    let [four, five, six] = [entry(4, "four"), entry(5, "five"), entry(6, "six")];
    let conflict = || Err(SandboxStoreError::SequenceConflict);
    for (log, answer) in [
        (vec![five.clone(), six.clone()], Ok(true)),
        (vec![four.clone(), five.clone()], Ok(false)),
        (vec![four.clone()], Ok(false)),
        (vec![], Ok(false)),
        (
            vec![four.clone(), entry(5, "other"), six.clone()],
            conflict(),
        ),
        (vec![four.clone(), six.clone()], conflict()),
        (vec![four, five, six, entry(7, "seven")], conflict()),
    ] {
        let case = case().logged(log);
        let seen = case.confirm().await;
        assert_eq!((seen.answer, seen.scans), (answer, whole_scan()));
        // The event is read only after the whole log was confirmed.
        let event = seen.reads.contains(&"sandbox_events".to_owned());
        assert_eq!(event, seen.reads.len() == 4);
    }
    let damaged = SandboxStoreError::Corrupt("the log".into());
    for (error, expected) in [
        (TransactionLogError::Domain(damaged.clone()), damaged),
        (
            TransactionLogError::Driver(Error::custom("lost")),
            SandboxStoreError::Unavailable(Error::custom("lost").to_string()),
        ),
    ] {
        let mut case = case();
        case.log = Err(error);
        assert_eq!(case.confirm().await.answer, Err(expected));
    }
    let same = <u8 as PartialEq>::eq;
    use PublishedStep::{Changed, Earlier, Published};
    for (first, seq, expected, step) in [
        (Some(5), 4, Some(&1), Earlier),
        (Some(5), 5, Some(&1), Published),
        (Some(5), 6, Some(&1), Published),
        (Some(5), 5, Some(&2), Changed),
        (Some(5), 5, None, Changed),
        (Some(5), 4, None, Earlier),
        (None, 5, Some(&1), Earlier),
        (None, 5, None, Earlier),
    ] {
        assert_eq!(published_step(first, seq, &1, expected, same), step);
    }
    assert!(log_whole(0, 0) && log_whole(2, 2) && !log_whole(1, 2) && !log_whole(3, 2));
}

#[tokio::test]
async fn a_published_event_must_be_stored() {
    let missing = case().lose("sandbox_events").confirm().await;
    assert_eq!(missing.answer, Ok(false));
    assert_eq!(missing.reads.len(), 4);
    let mut other = case().receipt.event.unwrap();
    other.appended_at = "2026-09-05T00:00:01Z".into();
    let row = event_document(&other).unwrap();
    let changed = case().store("sandbox_events", row).confirm().await;
    assert_eq!(changed.answer, Err(SandboxStoreError::SequenceConflict));
    for (published, stored, confirmed) in [
        (true, true, true),
        (true, false, false),
        (false, false, true),
        (false, true, true),
    ] {
        assert_eq!(event_confirmed(published, stored), confirmed);
    }
}

#[tokio::test]
async fn an_adopted_publication_is_confirmed_by_its_record() {
    assert!(recorded(ADOPTED).receipt.pending_adoption());
    for ordinary in ["", "pending-worker:v1", "pending-worker:v2:fixture"] {
        assert!(!recorded(ordinary).receipt.pending_adoption(), "{ordinary}");
    }
    assert!(!case().receipt.pending_adoption());

    // An ordinary record is asked after every row was compared, and the log is not scanned.
    let whole = recorded("ordinary").confirm().await;
    assert_eq!(whole.answer, Ok(true));
    let parts = ["agents", "sandboxes", "worktrees", "known_reuse"];
    assert_eq!(whole.reads[..4], parts);
    assert_eq!(whole.reads[4..], ["sandbox_events"]);
    assert!(whole.scans.is_empty());
    let absent = recorded("ordinary").lose("agents").confirm().await;
    assert_eq!(absent.answer, Ok(false));

    // Later work on an adopted Agent and its Worktree does not matter, its Sandbox does.
    let mut later = recorded(ADOPTED).receipt.agent;
    later.revision += 1;
    let adopted = [
        recorded(ADOPTED).store("agents", agent_row(&later)),
        recorded(ADOPTED).lose("agents").lose("worktrees"),
    ];
    for case in adopted {
        let seen = case.confirm().await;
        assert_eq!(seen.answer, Ok(true));
        let parts = ["agents", "sandboxes", "known_reuse", "sandbox_events"];
        assert_eq!(seen.reads, parts);
        assert!(seen.scans.is_empty());
    }
    let unread = recorded(ADOPTED).store("agents", doc! {"_id": "agt_fixture", "record": 1});
    let unread = unread.confirm().await.answer;
    assert!(matches!(unread, Err(SandboxStoreError::Corrupt(_))));
    let sandbox = recorded(ADOPTED).lose("sandboxes").confirm().await;
    assert_eq!(sandbox.answer, Ok(false));
    assert_eq!(sandbox.reads, ["agents", "sandboxes"]);

    // The record must hold the Agent and the entries of the receipt, and must stand itself.
    let unknown = recorded(ADOPTED).lose("known_reuse").confirm().await;
    assert_eq!(unknown.answer, Ok(false));
    assert_eq!(unknown.reads, ["agents", "sandboxes", "known_reuse"]);
    let mut agent = recorded(ADOPTED);
    agent.receipt.segmented.as_mut().unwrap().agent = later;
    let mut logs = recorded(ADOPTED);
    logs.receipt.segmented.as_mut().unwrap().logs.pop();
    for other in [agent, logs] {
        let seen = other.confirm().await;
        assert_eq!(seen.answer, Ok(false));
        assert_eq!(seen.reads, ["agents", "sandboxes"]);
    }
    assert!(recorded_result(true, true));
    assert!(!recorded_result(false, true) && !recorded_result(true, false));
    assert_eq!(worktree_to_confirm(false, Some(7)), Some(7));
    assert_eq!(worktree_to_confirm(true, Some(7)), None);
    assert_eq!(worktree_to_confirm::<u8>(false, None), None);
}
