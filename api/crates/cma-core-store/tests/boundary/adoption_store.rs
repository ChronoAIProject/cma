//! The log store of an application whose database is the peer of one test.
use super::adoption_witness::starting;
use super::agent_log_legacy_proof::{FixtureReads, PlainScan};
use super::agent_log_writer_commit::Unstarted;
use super::mongo_peer::Peer;
use super::pending_adoption::read_sandbox;
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_log_segments::{
        capture::CaptureStore, log_store::SegmentLogStore, transaction_scope::TransactionIdentity,
        writer_commit::PublicationStore, SegmentCollections, TransactionLogError,
    },
    agent_log_storage::{
        legacy_proof::{LegacyProofStore, LogVisit},
        metadata::hash_raw,
        semantic_audit::SemanticAuditTerminal,
        summary::LogSummary,
    },
    agent_worker_transaction::{
        adoption_witness::unavailable, pending_adoption::selection::AdoptionStore,
    },
    CoreStore,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, Agent, AgentWorkLease},
};
use mongodb::{bson::Document, Client, ClientSession, Collection};
use std::sync::{atomic::AtomicBool, Arc, Mutex};

#[derive(Clone)]
pub(super) struct PeerLog {
    client: Client,
    agents: Collection<Document>,
    agent_log: Collection<Document>,
    segments: SegmentCollections,
    source_keys: Arc<AtomicBool>,
    core: CoreStore,
    /// The workers that an admission woke.
    pub(super) woken: Arc<Mutex<Vec<&'static str>>>,
}

impl PeerLog {
    pub(super) fn new(peer: &Peer) -> Self {
        let core = peer.store();
        let database = peer.client.database("peer_fixture");
        Self {
            client: peer.client.clone(),
            agents: database.collection("agents"),
            agent_log: database.collection("agent_log"),
            segments: SegmentCollections::new(&database),
            source_keys: Arc::new(AtomicBool::new(true)),
            core,
            woken: Arc::default(),
        }
    }

    pub(super) fn core(&self) -> &CoreStore {
        &self.core
    }

    pub(super) fn adoption(&self, enabled: bool) -> AdoptionStore<'_, Self> {
        AdoptionStore {
            log: self,
            core: &self.core,
            enabled,
            read_agent,
            read_sandbox,
        }
    }
}

/// A starting Agent whose worker holds it until the year 2100.
pub(super) fn leased() -> Agent {
    let mut agent = starting();
    agent.work.lease = Some(AgentWorkLease {
        holder: "work holder".into(),
        fence: 5,
        expires_at: "2100-01-01T00:00:00Z".into(),
    });
    agent
}

/// The peer's row carries the revision and the end of the work lease of that Agent.
fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = leased();
    agent.revision =
        row.get_i64("revision")
            .map_err(|_| SandboxStoreError::Corrupt("agent fixture".into()))? as u64;
    match (
        row.get_str("work_lease_expires_at"),
        agent.work.lease.as_mut(),
    ) {
        (Ok(expires), Some(lease)) => lease.expires_at = expires.into(),
        _ => agent.work.lease = None,
    }
    Ok(agent)
}

/// The category of a refusal.
pub(super) fn refusal(error: ApplyError) -> &'static str {
    match error {
        ApplyError::Driver(_) => "driver",
        ApplyError::AgentDuplicate => "duplicate",
        ApplyError::Domain(error) if error == unavailable() => "unresolved",
        ApplyError::Domain(SandboxStoreError::Corrupt(_)) => "corrupt",
        ApplyError::Domain(SandboxStoreError::Conflict) => "conflict",
        ApplyError::Domain(_) => "other",
    }
}

impl SegmentLogStore for PeerLog {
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

impl SemanticAuditTerminal for PeerLog {
    fn abort<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        Box::pin(async { unreachable!("no log is audited here") })
    }
    fn quarantine<'a>(&'a self, _: &'a Document) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async { unreachable!("no log is damaged here") })
    }
}

impl LegacyProofStore for PeerLog {
    type Caller = bool;

    fn bounded_log_enabled(&self, _: &AgentId) -> bool {
        true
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
        Box::pin(async { unreachable!("no log is damaged here") })
    }
    fn scan_log<'a>(
        &'a self,
        _: bool,
        _: &'a AgentId,
        _: u64,
        _: &'a mut ClientSession,
        _: bool,
        _: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        Box::pin(async { unreachable!("no log is scanned here") })
    }
}

impl CaptureStore for PeerLog {
    type Identity = TransactionIdentity;
    type Scan = PlainScan;
    const OTHER: bool = false;

    fn begin_scan(_: bool) -> PlainScan {
        PlainScan
    }
}

impl PublicationStore for PeerLog {
    type Transactions = Unstarted;

    fn replacement_fields(_: &Agent) -> Result<Document, SandboxStoreError> {
        unreachable!("no Agent is replaced here")
    }
}
