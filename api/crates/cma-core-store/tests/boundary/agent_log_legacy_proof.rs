use super::{agent_log_scan_telemetry::logged, retained_decisions::agent};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        capture_legacy::LegacyScan,
        log_store::SegmentLogStore,
        preview_budget::PreviewBudget,
        read_observation::{ReadObservation, ReadPort},
        SegmentCollections, TransactionLogError,
    },
    agent_log_storage::{
        activation_telemetry,
        legacy_proof::{read, rules::*, *},
        metadata::{hash_raw, history_identity},
        semantic_audit::SemanticAuditTerminal,
        summary::LogSummary,
        LogIntegrity, INTEGRITY_FIELD, QUARANTINE_FIELD,
    },
    trigger_first_messages::bind_first_message,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::{AgentId, WorkspaceId},
    sandbox::{store::SandboxStoreError, Agent, AgentLogCheckpoint, AgentLogEntry, AgentLogKind},
};
use mongodb::{
    bson::{
        deserialize_from_bson, deserialize_from_document, doc, serialize_to_document, Document,
        RawDocumentBuf,
    },
    options::ClientOptions,
    Client, ClientSession, Collection, Database, SessionCursor,
};
use std::{
    future::{Future, IntoFuture},
    sync::{atomic::AtomicBool, Arc, Mutex},
    time::Duration,
};

/// The store of an application whose database never answers.
pub(super) struct UnansweredStore {
    client: Client,
    agents: Collection<Document>,
    agent_log: Collection<Document>,
    segments: SegmentCollections,
    source_keys: AtomicBool,
    bounded: bool,
    effects: Arc<Mutex<Vec<&'static str>>>,
    /// What a complete scan delivers. Without rows no scan is expected.
    pub(super) rows: Vec<AgentLogEntry>,
}

impl UnansweredStore {
    pub(super) async fn new(bounded: bool) -> Self {
        let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
        options.server_selection_timeout = Some(Duration::from_millis(20));
        Self::on(Client::with_options(options).unwrap(), bounded)
    }

    /// The same store on a client whose server answers.
    pub(super) fn on(client: Client, bounded: bool) -> Self {
        let database = client.database("cma");
        Self {
            agents: database.collection("agents"),
            agent_log: database.collection("agent_log"),
            segments: SegmentCollections::new(&database),
            source_keys: AtomicBool::new(true),
            bounded,
            effects: Arc::default(),
            rows: Vec::new(),
            client,
        }
    }

    /// The same store on another client. Both keep one list of effects.
    pub(super) fn with_client(&self, client: &Client) -> Self {
        Self {
            effects: Arc::clone(&self.effects),
            ..Self::on(client.clone(), self.bounded)
        }
    }

    pub(super) fn effect(&self, effect: &'static str) {
        self.effects.lock().unwrap().push(effect);
    }

    pub(super) fn effects(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.effects.lock().unwrap())
    }
}

/// Decode the stored Agent with the binding of its first message, or without a record the fixture Agent with the head of its row.
pub(super) struct FixtureReads;

pub(super) struct Uncounted;

impl ReadObservation for Uncounted {
    fn document(&mut self, _: usize) {}
    fn complete(&mut self) {}
    fn next_in_session<'a>(
        &'a mut self,
        cursor: &'a mut SessionCursor<RawDocumentBuf>,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<Option<RawDocumentBuf>>> + Send + 'a {
        async move { cursor.next(session).await.transpose() }
    }
}

impl ReadPort for FixtureReads {
    type Observation = Uncounted;
    const SOURCE_KEY_INDEX: &'static str = "unused";

    fn find(_: &str) -> Self::Observation {
        Uncounted
    }
    fn evidence_lag(_: &'static str, _: i64, _: i64) {}
    fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
        match row.get("record") {
            Some(record) => {
                let mut agent: Agent = deserialize_from_bson(record.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                bind_first_message(row, &mut agent)?;
                Ok(agent)
            }
            None => Ok(agent_at(row.get_i64("last").unwrap() as u64)),
        }
    }
    fn measure_segmented_point<F>(read: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send,
    {
        read.into_future()
    }
    async fn inspect_source_key_index(_: &Database) -> Result<Vec<Document>, &'static str> {
        Err("no answer")
    }
}

impl SegmentLogStore for UnansweredStore {
    type Reads = FixtureReads;

    fn client(&self) -> &Client {
        &self.client
    }
    fn agents(&self) -> &Collection<Document> {
        &self.agents
    }
    fn agent_log(&self) -> &Collection<Document> {
        &self.agent_log
    }
    fn segments(&self) -> &SegmentCollections {
        &self.segments
    }
    fn source_key_index(&self) -> &AtomicBool {
        &self.source_keys
    }
    fn active_log_proofs(&self) -> bool {
        true
    }
}

impl SemanticAuditTerminal for UnansweredStore {
    fn abort<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        Box::pin(async { self.effects.lock().unwrap().push("abort") })
    }
    fn quarantine<'a>(
        &'a self,
        row: &'a Document,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(quarantine_row(self, row))
    }
}

impl LegacyProofStore for UnansweredStore {
    /// Two callers. Only `true` keeps its own disposition.
    type Caller = bool;

    fn bounded_log_enabled(&self, _: &AgentId) -> bool {
        self.bounded
    }
    fn hash_head(&self) -> fn(&[u8]) -> [u8; 32] {
        hash_raw
    }
    fn disposition_caller() -> bool {
        true
    }
    fn audit_corruption<'a>(
        &'a self,
        _: &'a Agent,
        _: bool,
        _: &'a mut ClientSession,
        _: bool,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async { self.effects.lock().unwrap().push("audit") })
    }
    fn scan_log<'a>(
        &'a self,
        caller: bool,
        id: &'a AgentId,
        through: u64,
        _: &'a mut ClientSession,
        snapshot: bool,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        Box::pin(async move {
            let first = self
                .rows
                .first()
                .expect("an unanswered Agent read comes first");
            assert_eq!((caller, snapshot, id), (false, true, &first.agent_id));
            assert_eq!(through, 4);
            for row in &self.rows {
                visit(row.clone()).map_err(TransactionLogError::Domain)?;
            }
            Ok(LogSummary::default())
        })
    }
}

/// Scan accounting that only runs the reads.
pub(super) struct PlainScan;

impl LegacyScan for PlainScan {
    fn observe<'a, F>(&'a mut self, future: F, _: bool) -> BoxFuture<'a, F::Output>
    where
        F: Future + Send + 'a,
    {
        Box::pin(future)
    }
    fn document(&mut self, _: usize) {}
    fn complete(&mut self) {}
}

pub(super) fn agent_at(last: u64) -> Agent {
    let mut agent = agent();
    agent.conversation.last_seq = last;
    agent
}

/// A checkpoint of this Agent. Past the first row it must have seen the creation event.
pub(super) fn checkpoint(agent: &Agent, through: u64, valid: bool) -> AgentLogCheckpoint {
    let mut stored = serialize_to_document(&AgentLogCheckpoint::empty()).unwrap();
    let generation = agent.conversation.runtime_generation.map(|at| at as i64);
    stored.insert("runtime_generation", generation);
    stored.insert("through_seq", through as i64);
    stored.insert("creation_seen", through > 0);
    stored.insert("valid", valid);
    deserialize_from_document(stored).unwrap()
}

fn integrity(agent: &Agent, head: u64, valid: bool) -> LogIntegrity {
    let semantic = checkpoint(agent, head, valid);
    LogIntegrity {
        head_seq: head,
        entry_count: head,
        encoded_bytes: 10 * head as usize,
        head_hash: [head as u8; 32],
        bound_agent_revision: agent.revision,
        history_identity: history_identity(agent),
        semantic,
    }
}

fn row(last: u64, integrity: Option<LogIntegrity>) -> Document {
    let mut row = doc! { "last": last as i64 };
    if let Some(integrity) = integrity {
        row.insert(INTEGRITY_FIELD, integrity.to_document().unwrap());
    }
    row
}

fn kind<T>(result: Result<Option<T>, TransactionLogError>) -> &'static str {
    match result {
        Ok(Some(_)) => "proved",
        Ok(None) => "unproved",
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_))) => "corrupt",
        Err(TransactionLogError::Domain(_)) => "refused",
        Err(TransactionLogError::Driver(_)) => "driver",
    }
}

#[tokio::test]
async fn a_stored_prefix_proves_only_its_own_agent_and_rows() {
    let store = UnansweredStore::new(true).await;
    let mut session = store.client.start_session().await.unwrap();
    let agent = agent_at(4);
    let current = || integrity(&agent, 4, true);
    let mut restarted = agent.clone();
    restarted.conversation.runtime_generation = Some(3);
    let mut quarantined = row(4, Some(current()));
    quarantined.insert(QUARANTINE_FIELD, doc! { "format": 1_i64 });
    let ahead = row(4, Some(integrity(&agent, 5, false)));
    let changed = |change: fn(&mut LogIntegrity)| {
        let mut proof = integrity(&agent, 4, false);
        change(&mut proof);
        row(4, Some(proof))
    };
    // The first group ends before a read. The second reads a row and gets no answer.
    for (case, row, expected) in [
        ("quarantined", quarantined.clone(), "corrupt"),
        ("no proof", row(4, None), "unproved"),
        ("ahead", ahead.clone(), "corrupt"),
        ("count", changed(|proof| proof.entry_count = 3), "corrupt"),
        (
            "history",
            changed(|proof| proof.history_identity = [0; 32]),
            "corrupt",
        ),
        (
            "checkpoint",
            row(4, Some(integrity(&restarted, 4, true))),
            "corrupt",
        ),
        (
            "invalid checkpoint",
            row(4, Some(integrity(&restarted, 4, false))),
            "driver",
        ),
        ("tail", row(4, Some(current())), "driver"),
        (
            "older proof",
            row(4, Some(integrity(&restarted, 3, true))),
            "driver",
        ),
    ] {
        let read = read_only_summary(&store, &agent, &row, &mut session, false).await;
        assert_eq!(kind(read), expected, "{case}");
    }
    let empty = agent_at(0);
    for row in [row(0, None), row(0, Some(integrity(&empty, 0, true)))] {
        let read = read_only_summary(&store, &empty, &row, &mut session, true).await;
        assert_eq!(kind(read), "driver", "an empty log still owns no row");
    }
    assert!(store.effects().is_empty());

    // Only new damage is audited. Quarantine follows the abort and keeps its own error.
    for (row, keeps, expected, effects) in [
        (&ahead, false, "driver", vec!["audit", "abort"]),
        (&ahead, true, "corrupt", vec!["audit"]),
        (&quarantined, false, "driver", vec!["abort"]),
        (&quarantined, true, "corrupt", vec![]),
        (&row(4, None), false, "unproved", vec![]),
        (&changed(|_| ()), false, "driver", vec![]),
    ] {
        let read = trusted_summary(&store, &agent, row, keeps, &mut session, false).await;
        assert_eq!(kind(read), expected);
        assert_eq!(store.effects(), effects);
    }

    let older = row(4, Some(integrity(&agent, 3, true)));
    for (row, expected) in [
        (&older, "unproved"),
        (&row(4, None), "unproved"),
        (&ahead, "unproved"),
        (&row(4, Some(integrity(&restarted, 4, true))), "corrupt"),
        (&row(4, Some(current())), "driver"),
    ] {
        let read = trusted_summary_and_tail_at_head(&store, &agent, row, &mut session).await;
        assert_eq!(kind(read), expected);
    }

    let entry = |seq| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    };
    let raw = RawDocumentBuf::try_from(&log_document(&entry(4)).unwrap()).unwrap();
    let mut proof = integrity(&agent, 4, true);
    proof.head_hash = hash_raw(raw.as_bytes());
    let tail = |agent: &Agent, proof: &LogIntegrity| {
        kind(authenticated_tail(agent, proof, &raw, hash_raw).map(Some))
    };
    assert_eq!(tail(&agent, &proof), "proved");
    let mut foreign = agent.clone();
    foreign.id = AgentId("another-agent".into());
    assert_eq!(tail(&foreign, &proof), "corrupt");
    assert_eq!(tail(&agent, &integrity(&agent, 4, true)), "corrupt");
    proof.head_seq = 3;
    assert_eq!(tail(&agent, &proof), "corrupt");
}

#[tokio::test]
async fn a_public_read_proves_without_any_write() {
    let mut store = UnansweredStore::new(true).await;
    let mut session = store.client.start_session().await.unwrap();
    let agent = agent_at(4);
    let damaged = row(4, Some(integrity(&agent, 5, false)));
    let unread = row(4, Some(integrity(&agent, 4, false)));
    let proof = |result| match result {
        Ok(prefix_proved) => format!("{prefix_proved}"),
        Err(SandboxStoreError::Corrupt(_)) => "corrupt".into(),
        Err(SandboxStoreError::Unavailable(_)) => "unavailable".into(),
        Err(_) => "refused".into(),
    };
    for bounded in [true, false] {
        store.bounded = bounded;
        for (row, expected) in [
            (&row(4, None), "false"),
            (&damaged, "corrupt"),
            (&unread, "unavailable"),
        ] {
            let read = read::legacy_proof(&store, &agent, row, &mut session).await;
            assert_eq!(proof(read), expected);
        }
    }
    let mut budget = PreviewBudget::<FixtureReads>::new();
    let preview = read::preview_legacy_proof(&store, &agent, &damaged, &mut session, &mut budget);
    assert_eq!(kind(preview.await.map(Some)), "corrupt");
    let agent_read = read::read_proven_agent(&store, &agent.id, &mut session).await;
    assert!(matches!(agent_read, Err(SandboxStoreError::Unavailable(_))));
    let scan = read::scan_complete_log_with_session(false, &store, &agent, &mut session).await;
    assert_eq!(kind(scan.map(Some)), "driver");
    let point = point_read(&store, doc! { "_id": "row" }, true, &mut session, true).await;
    assert_eq!(kind(point), "driver");
    assert!(store.effects().is_empty(), "no abort, audit or quarantine");

    let created = |seq, workspace: WorkspaceId| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: workspace,
            worktree_id: agent.creation_worktree_id().clone(),
        },
    };
    let own = agent.workspace_id.clone();
    assert!(read::check_creation(&agent, &created(1, own.clone())).is_ok());
    assert!(read::check_creation(&agent, &created(2, own)).is_err());
    let other = WorkspaceId("another-workspace".into());
    assert!(read::check_creation(&agent, &created(1, other)).is_err());
    activation_telemetry::record(activation_telemetry::Event::WindowScanAvoided);
    activation_telemetry::emit();
}

#[test]
fn proof_choices_keep_their_order_and_scope() {
    let start = |quarantined, head, stored: Result<Option<u8>, &'static str>| match proof_start(
        quarantined,
        head,
        || stored,
    ) {
        Ok(ProofStart::Quarantined) => "quarantined",
        Ok(ProofStart::ProbeEmptyLog) => "probe",
        Ok(ProofStart::Unproved) => "unproved",
        Ok(ProofStart::Stored(_)) => "stored",
        Err(error) => error,
    };
    assert_eq!(start(true, 4, Err("damaged")), "quarantined");
    assert_eq!(start(false, 4, Err("damaged")), "damaged");
    assert_eq!(start(false, 4, Ok(Some(7))), "stored");
    assert_eq!(start(false, 0, Ok(None)), "probe");
    assert_eq!(start(false, 1, Ok(None)), "unproved");

    let prefix = |head, entries, history, hash, captured, valid, agrees| {
        let stored = StoredPrefix {
            head,
            entries,
            bytes: if head == 0 { 0 } else { 9 },
            through: head,
            history,
            head_hash: hash,
        };
        let limits = PrefixLimits {
            entries: 8,
            bytes: 90,
        };
        prefix_admission(stored, &[5, 6], 2, captured, limits, valid, || agrees)
    };
    let admission = |head, entries, captured, valid, agrees| {
        prefix(head, entries, &[5, 6], &[0, 1], captured, valid, agrees)
    };
    use PrefixAdmission::{Ahead, Corrupt, Current, Stale};
    assert_eq!(admission(4, 4, (4, 2), true, true), Current);
    assert_eq!(admission(4, 4, (4, 2), true, false), Corrupt);
    assert_eq!(admission(4, 4, (4, 2), false, false), Current);
    assert_eq!(admission(4, 4, (5, 3), true, false), Stale);
    assert_eq!(admission(6, 4, (4, 2), true, true), Ahead);
    assert_eq!(admission(4, 3, (5, 3), true, true), Corrupt);
    for history in [&[5, 7][..], &[5], &[]] {
        let foreign = prefix(4, 4, history, &[0, 1], (4, 2), true, true);
        assert_eq!(foreign, Corrupt, "another history");
    }
    let empty = |hash| prefix(0, 0, &[5, 6], hash, (0, 2), true, true);
    assert_eq!(empty(&[0, 0]), Current);
    assert_eq!(empty(&[0, 1]), Corrupt);
    assert!(log_is_empty(None::<&u8>) && !log_is_empty(Some(&1)));

    let outcome = |row: Option<&u8>, valid| prefix_outcome(row, valid);
    assert_eq!(outcome(Some(&1), true), PrefixOutcome::Corrupt);
    assert_eq!(outcome(None, true), PrefixOutcome::Proved);
    assert_eq!(outcome(None, false), PrefixOutcome::Unproved);
    assert!(anchor_current(Some((4, 2)), (4, 2)));
    assert!(!anchor_current(Some((4, 1)), (4, 2)));

    use ProofResult::{Proved, Refused, Unproved};
    assert!(audits_corruption(false, ProofResult::Corrupt));
    assert!(!audits_corruption(true, ProofResult::Corrupt));
    let exact = |left: &&str, right: &&str| left == right;
    let quarantined = |caller, result| quarantines(&caller, &"commands", exact, result);
    assert!(!quarantined("commands", ProofResult::Corrupt));
    assert!(quarantined("history", ProofResult::Corrupt));
    assert!(!quarantined("history", Refused));
    let used = |bounded, result| {
        let Disclosure { summary, scan } = disclosure(bounded, result);
        (summary, scan)
    };
    assert_eq!(used(true, Proved), (true, Some(ScanNote::Avoided)));
    assert_eq!(used(true, Unproved), (false, Some(ScanNote::Fallback)));
    assert_eq!(used(true, Refused), (false, None));
    assert_eq!(used(false, Proved), (false, None));
    assert!(notes_quarantine(true, true) && !notes_quarantine(false, true));

    let mut changed = agent();
    changed.revision += 1;
    let same = <Agent as PartialEq>::eq;
    assert!(agent_unchanged(&agent(), &agent(), same));
    assert!(!agent_unchanged(&changed, &agent(), same));
    assert!(reads_legacy(None::<&u8>) && !reads_legacy(Some(&2)));
}

#[test]
fn a_prefix_check_has_four_results() {
    assert_eq!(proof_result(&Ok(Some(4))), ProofResult::Proved);
    assert_eq!(proof_result::<u64>(&Ok(None)), ProofResult::Unproved);
    super::agent_log_refusals::assert_refusals(
        |refusal| format!("{:?}", proof_result::<u64>(&Err(refusal.clone().into()))),
        &[("Corrupt", "Corrupt")],
        "Refused",
    );
    let driver = TransactionLogError::Driver(mongodb::error::Error::custom("driver"));
    assert_eq!(proof_result::<u64>(&Err(driver)), ProofResult::Refused);
}

#[test]
fn a_change_reports_every_activation_counter_once() {
    use activation_telemetry::Event;
    let events = [
        (Event::Prepared, "prepared"),
        (Event::Reused, "reused"),
        (Event::Failed, "preparation_failed"),
        (Event::Busy, "preparation_busy"),
        (Event::Fallback, "fallback"),
        (Event::Quarantined, "quarantined"),
        (Event::QuarantineWritten, "quarantine_written"),
        (Event::WriteScanAvoided, "write_scan_avoided"),
        (Event::WindowScanAvoided, "window_scan_avoided"),
    ];
    // The counters belong to the process, so another test may take one report.
    let report = |event| {
        let lines = (0..100).map(|_| {
            activation_telemetry::record(event);
            logged(activation_telemetry::emit)
        });
        lines.into_iter().find(|lines| !lines.is_empty()).unwrap()
    };
    let value = |line: &str, name: &str| -> u64 {
        assert!(line.contains(&format!("outcome=\"{name}\"")), "{line}");
        let (_, value) = line.split_once("value=").unwrap();
        value.split_whitespace().next().unwrap().parse().unwrap()
    };
    for (index, (event, name)) in events.into_iter().enumerate() {
        let (before, after) = (report(event), report(event));
        assert_eq!((before.len(), after.len()), (events.len(), events.len()));
        assert!(value(&after[index], name) > value(&before[index], name));
    }
    let silent = (0..100).any(|_| logged(activation_telemetry::emit).is_empty());
    assert!(silent, "an unchanged counter is not reported again");
}
