//! What one worker publication wrote, read back at the time of its unknown commit.
use super::{
    admission_records::{collections, Rows},
    agent_reuse_history::legacy_row,
    control_lineage::parents,
    history_log::{damage, quarantined, HistoryLog},
    mongo_peer::Peer,
    recorded_publication, retained_decisions,
};
use cma_core_store::{
    agent_log_segments::{TransactionLogError, PUBLICATIONS},
    agent_log_storage::scan_telemetry::ScanCaller,
    agent_worker_transaction::publication_receipt::{
        confirm_publication, rules::*, PublicationReceipt, PublicationRows,
    },
    sandbox_storage::event_records::event_document,
    worktrees::worktree_document,
};
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, Sandbox, SandboxEvent,
    SandboxEventKind,
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, Document, Timestamp},
    error::Error,
};

const NOW: &str = "2026-09-05T00:00:00Z";
const TIME: Timestamp = Timestamp {
    time: 70,
    increment: 3,
};
const ADOPTED: &str = "pending-worker:v1:fixture";

fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    deserialize_from_bson(row.get("record").cloned().unwrap_or(Bson::Null))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn entry(seq: u64, name: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: retained_decisions::agent().id,
        seq,
        appended_at: NOW.into(),
        kind: AgentLogKind::AgentMessage {
            content: name.into(),
        },
    }
}

/// One receipt beside the stored rows and the stored log.
struct Case {
    receipt: PublicationReceipt,
    rows: Rows,
    log: Result<Vec<AgentLogEntry>, TransactionLogError>,
}

/// What a readback answered, the collections it read and the scans it asked for.
struct Seen {
    answer: Result<bool, SandboxStoreError>,
    reads: Vec<String>,
    scans: Vec<(ScanCaller, String, u64, &'static str)>,
    quarantined: bool,
}

/// The entries before the publication.
fn earlier() -> Vec<AgentLogEntry> {
    (1..=4).map(|seq| entry(seq, "earlier")).collect()
}

fn agent_row(agent: &Agent) -> Document {
    legacy_row(agent)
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
    ]);
    let logs = vec![entry(5, "five"), entry(6, "six")];
    let log = [earlier(), logs.clone()].concat();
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
fn recorded(key: &str) -> Case {
    let mut case = case();
    let (agent, logs) = (&case.receipt.agent, &case.receipt.logs);
    let record = recorded_publication::recorded(agent, key, logs);
    let row = recorded_publication::agent_row(agent);
    case.rows.0.extend(recorded_publication::stored(&record));
    case.receipt.segmented = Some(record);
    case.store("agents", row)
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
            log: log.logs(),
            core: &core,
            read_sandbox,
            caller: ScanCaller::UnknownCommitProof,
        };
        let answer = confirm_publication(&rows, &self.receipt, TIME).await;
        let sent = peer.sent();
        let quarantined = quarantined(&sent);
        let finds = |command: &Document| command.contains_key("find");
        let commands: Vec<_> = sent.into_iter().filter(finds).collect();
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
            quarantined,
        }
    }
}

fn whole_scan() -> Vec<(ScanCaller, String, u64, &'static str)> {
    scan_of(6)
}

/// One scan of the published Agent that read this number of rows.
fn scan_of(rows: u64) -> Vec<(ScanCaller, String, u64, &'static str)> {
    let caller = ScanCaller::UnknownCommitProof;
    vec![(caller, "agt_fixture".into(), rows, "snapshot")]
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
        log: log.logs(),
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
    let [five, six] = [entry(5, "five"), entry(6, "six")];
    let after = |later: &[&AgentLogEntry]| {
        let later = later.iter().map(|entry| (*entry).clone());
        earlier().into_iter().chain(later).collect::<Vec<_>>()
    };
    // Another entry in the place of a published one is no damage. A log that is short, long or
    // without one of its positions is.
    for (log, rows, whole, damaged) in [
        (after(&[&five, &six]), 6, true, false),
        (after(&[&entry(5, "other"), &six]), 5, false, false),
        (after(&[&five]), 5, false, true),
        (after(&[&six]), 5, false, true),
        (after(&[&five, &six, &entry(7, "seven")]), 7, false, true),
        (vec![], 0, false, true),
    ] {
        let seen = case().logged(log).confirm().await;
        let refused = || SandboxStoreError::SequenceConflict;
        assert_eq!(seen.answer, whole.then_some(true).ok_or_else(refused));
        assert_eq!((seen.scans, seen.quarantined), (scan_of(rows), damaged));
        // The event is read only after the whole log was confirmed.
        assert_eq!(seen.reads.contains(&"sandbox_events".to_owned()), whole);
    }
    let mut damaged = case();
    damaged.log = Err(damage());
    let seen = damaged.confirm().await;
    assert!(matches!(seen.answer, Err(SandboxStoreError::Corrupt(_))));
    assert_eq!((seen.scans, seen.quarantined), (scan_of(1), true));
    let mut silent = case();
    silent.log = Err(TransactionLogError::Driver(Error::custom("lost")));
    let seen = silent.confirm().await;
    let lost = |error: &SandboxStoreError| matches!(error, SandboxStoreError::Unavailable(text) if text.contains("lost"));
    assert!(seen.answer.as_ref().is_err_and(lost), "{:?}", seen.answer);
    assert_eq!((seen.scans, seen.quarantined), (scan_of(0), false));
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
    let parts = ["agents", "sandboxes", "worktrees", PUBLICATIONS, "agents"];
    assert_eq!(whole.reads[..5], parts);
    assert_eq!(whole.reads.last().unwrap(), "sandbox_events");
    assert!(whole.scans.is_empty());
    let absent = recorded("ordinary").lose("agents").confirm().await;
    assert_eq!(absent.answer, Ok(false));

    // Later work on an adopted Agent and its Worktree does not matter, its Sandbox does.
    let mut later = recorded(ADOPTED).receipt.agent;
    later.revision += 1;
    let changed = recorded_publication::agent_row(&later);
    let adopted = [
        recorded(ADOPTED).store("agents", changed),
        recorded(ADOPTED).lose("worktrees"),
    ];
    for case in adopted {
        let seen = case.confirm().await;
        assert_eq!(seen.answer, Ok(true));
        assert_eq!(seen.reads[..3], ["agents", "sandboxes", PUBLICATIONS]);
        assert_eq!(seen.reads.last().unwrap(), "sandbox_events");
        assert!(seen.scans.is_empty());
    }
    // A record whose own Agent is gone is damage, not an unknown commit.
    let gone = recorded(ADOPTED).lose("agents").confirm().await;
    assert!(matches!(gone.answer, Err(SandboxStoreError::Corrupt(_))));
    let unread = recorded(ADOPTED).store("agents", doc! {"_id": "agt_fixture", "record": 1});
    let unread = unread.confirm().await.answer;
    assert!(matches!(unread, Err(SandboxStoreError::Corrupt(_))));
    let sandbox = recorded(ADOPTED).lose("sandboxes").confirm().await;
    assert_eq!(sandbox.answer, Ok(false));
    assert_eq!(sandbox.reads, ["agents", "sandboxes"]);

    // The record must hold the Agent and the entries of the receipt, and must stand itself.
    let unknown = recorded(ADOPTED).lose(PUBLICATIONS).confirm().await;
    assert_eq!(unknown.answer, Ok(false));
    assert_eq!(unknown.reads, ["agents", "sandboxes", PUBLICATIONS]);
    let mut agent = recorded(ADOPTED);
    agent.receipt.segmented.as_mut().unwrap().next = later;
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
