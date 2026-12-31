//! The log store of an application whose complete scan returns the entries of one test.
use super::{
    agent_log_legacy_proof::{FixtureReads, PlainScan},
    agent_log_writer_commit::Unstarted,
    mongo_peer::Peer,
};
use cma_core_store::{
    agent_log_segments::{
        capture::CaptureStore, log_store::SegmentLogStore, transaction_scope::TransactionIdentity,
        writer_commit::PublicationStore, SegmentCollections, TransactionLogError,
    },
    agent_log_storage::{
        append_readback::CompleteLogReader,
        complete_scan::IntegrityFailurePolicy,
        legacy_proof::{LegacyProofStore, LogVisit},
        metadata::hash_raw,
        scan_telemetry::ScanCaller,
        semantic_audit::SemanticAuditTerminal,
        summary::LogSummary,
    },
    sandbox_storage::agent_records::agent_replacement_fields,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
};
use mongodb::{bson::Document, Client, ClientSession, Collection};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex,
};

type Scanned = Result<Vec<AgentLogEntry>, TransactionLogError>;

pub(super) struct HistoryLog {
    client: Client,
    agents: Collection<Document>,
    agent_log: Collection<Document>,
    segments: SegmentCollections,
    source_keys: AtomicBool,
    cohort: bool,
    log: Mutex<Option<Scanned>>,
    summary: Mutex<Option<LogSummary>>,
    scans: Mutex<Vec<(ScanCaller, String, u64, &'static str)>>,
    aborts: AtomicUsize,
}

impl HistoryLog {
    /// The same store, with this choice for the Agents whose logs are read in part.
    pub(super) fn in_cohort(self, cohort: bool) -> Self {
        Self { cohort, ..self }
    }

    /// Give the next complete scan this summary instead of the common one.
    pub(super) fn summarized(self, summary: LogSummary) -> Self {
        *self.summary.lock().unwrap() = Some(summary);
        self
    }

    /// Give the next complete scan this result.
    pub(super) fn answer(&self, log: Scanned) {
        *self.log.lock().unwrap() = Some(log);
    }

    /// A store whose one complete scan has this result.
    pub(super) fn new(peer: &Peer, log: Scanned) -> Self {
        let database = peer.client.database("peer_fixture");
        Self {
            client: peer.client.clone(),
            agents: database.collection("agents"),
            agent_log: database.collection("agent_log"),
            segments: SegmentCollections::new(&database),
            source_keys: AtomicBool::new(true),
            cohort: true,
            log: Mutex::new(Some(log)),
            summary: Mutex::default(),
            scans: Mutex::default(),
            aborts: AtomicUsize::default(),
        }
    }

    fn visit_all(
        &self,
        caller: ScanCaller,
        agent_id: &AgentId,
        through: u64,
        policy: &'static str,
        visit: &mut LogVisit<'_>,
    ) -> Result<LogSummary, TransactionLogError> {
        let scan = (caller, agent_id.to_string(), through, policy);
        self.scans.lock().unwrap().push(scan);
        let log = self.log.lock().unwrap().take().expect("one scan");
        for entry in log? {
            visit(entry).map_err(TransactionLogError::Domain)?;
        }
        let own = self.summary.lock().unwrap().take();
        Ok(own.unwrap_or_else(summary))
    }

    /// How often a proof ended its transaction.
    pub(super) fn aborts(&self) -> usize {
        self.aborts.load(Ordering::SeqCst)
    }

    /// The caller, the Agent, the end and the damage policy of every scan.
    pub(super) fn scans(&self) -> Vec<(ScanCaller, String, u64, &'static str)> {
        std::mem::take(&mut *self.scans.lock().unwrap())
    }
}

/// The summary that the scan of a test returns.
pub(super) fn summary() -> LogSummary {
    LogSummary {
        entry_count: 11,
        encoded_bytes: 12,
        head_hash: [13; 32],
        semantic: None,
    }
}

impl SegmentLogStore for HistoryLog {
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

impl SemanticAuditTerminal for HistoryLog {
    fn abort<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        self.aborts.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }
    fn quarantine<'a>(&'a self, _: &'a Document) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async { unreachable!("the scan of the application owns its quarantine") })
    }
}

impl LegacyProofStore for HistoryLog {
    type Caller = ScanCaller;

    fn bounded_log_enabled(&self, _: &AgentId) -> bool {
        self.cohort
    }
    fn hash_head(&self) -> fn(&[u8]) -> [u8; 32] {
        hash_raw
    }
    fn disposition_caller() -> ScanCaller {
        ScanCaller::CommandReconciliation
    }
    fn audit_corruption<'a>(
        &'a self,
        _: &'a Agent,
        _: ScanCaller,
        _: &'a mut ClientSession,
        _: bool,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async { unreachable!("a kept summary is read without an audit") })
    }
    fn scan_log<'a>(
        &'a self,
        _: ScanCaller,
        _: &'a AgentId,
        _: u64,
        _: &'a mut ClientSession,
        _: bool,
        _: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        Box::pin(async { unreachable!("the damage policy belongs to the complete scan") })
    }
}

impl CompleteLogReader for HistoryLog {
    fn scan_complete<'a>(
        &'a self,
        caller: ScanCaller,
        agent_id: &'a AgentId,
        through: u64,
        session: &'a mut ClientSession,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        assert!(session.snapshot_time().is_some(), "the scan has a snapshot");
        Box::pin(async move { self.visit_all(caller, agent_id, through, "snapshot", visit) })
    }

    fn scan_in_transaction<'a>(
        &'a self,
        caller: ScanCaller,
        agent_id: &'a AgentId,
        through: u64,
        _: &'a mut ClientSession,
        failure_policy: IntegrityFailurePolicy,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        let policy = match failure_policy {
            IntegrityFailurePolicy::Quarantine => "quarantine",
            IntegrityFailurePolicy::ReportOnly => "report",
        };
        Box::pin(async move { self.visit_all(caller, agent_id, through, policy, visit) })
    }
}

impl CaptureStore for HistoryLog {
    type Identity = TransactionIdentity;
    type Scan = PlainScan;
    const OTHER: ScanCaller = ScanCaller::Other;

    fn begin_scan(_: ScanCaller) -> PlainScan {
        PlainScan
    }
}

impl PublicationStore for HistoryLog {
    type Transactions = Unstarted;

    fn replacement_fields(agent: &Agent) -> Result<Document, SandboxStoreError> {
        agent_replacement_fields(agent)
    }
}
