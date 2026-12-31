//! Bind the original CMA observations and transactions to Core Store scans.
use super::*;
use crate::store::{
    agent_log_segments::source_keys::CmaReadPort,
    agent_log_telemetry::{scan_with_clock, Scan},
};
use crate::store::{
    cooperative_budget::Policy,
    execution_sections::{Clock, MonotonicClock},
    task_audit::{measure_evidence_read, EvidenceRead},
};
use cma_core_store::agent_log_storage::{
    complete_scan::{self, CompleteLogAudit, CompleteScanOptions},
    scan as store_scan,
    scan_options::ScanOptions as StoreScanOptions,
    semantic_audit::SemanticAuditTerminal,
};
pub(in crate::store) use complete_scan::IntegrityFailurePolicy;

pub(in crate::store) struct ScanOptions<C = MonotonicClock> {
    settings: StoreScanOptions,
    cooperation: Policy,
    clock: C,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self::new(false, Policy::default())
    }
}

impl ScanOptions {
    pub(in crate::store) fn new(snapshot: bool, cooperation: Policy) -> Self {
        Self {
            settings: StoreScanOptions::new(snapshot, cooperation.enabled),
            cooperation,
            clock: MonotonicClock,
        }
    }

    pub(in crate::store) fn with_limits(mut self, max_entries: u64, max_bytes: usize) -> Self {
        self.settings = self.settings.with_limits(max_entries, max_bytes);
        self
    }

    #[cfg(test)]
    pub(in crate::store) fn with_clock<C: Clock>(self, clock: C) -> ScanOptions<C> {
        ScanOptions {
            settings: self.settings,
            cooperation: self.cooperation,
            clock,
        }
    }
}

impl<C> ScanOptions<C> {
    // Retain the old cooperative delivery as a paired benchmark control.
    #[cfg(test)]
    pub(in crate::store) fn with_raw_batches(mut self, enabled: bool) -> Self {
        self.settings.raw_batches = enabled;
        self
    }
}

pub(in crate::store) async fn scan_complete_log_with_session<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    scan_complete_log_with_policy(
        caller,
        store,
        agent_id,
        last_seq,
        session,
        IntegrityFailurePolicy::Quarantine,
        visit,
    )
    .await
}

pub(in crate::store) async fn scan_complete_log_with_policy<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    failure_policy: IntegrityFailurePolicy,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    complete_scan::complete::<CmaReadPort, _>(
        &Audit { store, caller },
        agent_id,
        last_seq,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy,
        },
        visit,
    )
    .await
}

pub(in crate::store) async fn scan_complete_log_with_snapshot_session<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    scan_complete_log_with_snapshot_policy(
        caller,
        store,
        agent_id,
        last_seq,
        session,
        IntegrityFailurePolicy::Quarantine,
        visit,
    )
    .await
}

pub(in crate::store) async fn scan_complete_log_with_snapshot_policy<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    failure_policy: IntegrityFailurePolicy,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    complete_scan::complete::<CmaReadPort, _>(
        &Audit { store, caller },
        agent_id,
        last_seq,
        session,
        CompleteScanOptions {
            snapshot: true,
            failure_policy,
        },
        visit,
    )
    .await
}

pub(in crate::store) async fn publication_summary(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut mongodb::ClientSession,
) -> Result<LogSummary, TransactionLogError> {
    complete_scan::publication_summary::<CmaReadPort>(&Audit { store, caller }, agent, row, session)
        .await
}

/// The audit of a complete log with the accounting of this caller.
pub(in crate::store) struct Audit<'a> {
    store: &'a MongoSandboxStore,
    caller: ScanCaller,
}

impl<'a> Audit<'a> {
    // formal: no decision — Name the store and the caller of one audit.
    pub(in crate::store) fn new(store: &'a MongoSandboxStore, caller: ScanCaller) -> Self {
        Self { store, caller }
    }
}

impl SemanticAuditTerminal for Audit<'_> {
    // formal: no decision — Delegate to the original guarded abort.
    fn abort<'a>(&'a self, session: &'a mut mongodb::ClientSession) -> BoxFuture<'a, ()> {
        self.store.abort(session)
    }

    // formal: no decision — Forward the same aggregate to the legacy quarantine fence.
    fn quarantine<'a>(
        &'a self,
        row: &'a Document,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        self.store.quarantine(row)
    }
}

impl CompleteLogAudit for Audit<'_> {
    type Observation = Scan;

    fn agents(&self) -> &mongodb::Collection<Document> {
        &self.store.agents
    }

    fn source(&self) -> &mongodb::Collection<Document> {
        &self.store.agent_log
    }

    fn scan_options(&self, snapshot: bool) -> StoreScanOptions {
        StoreScanOptions::new(snapshot, self.store.scan_cooperation.enabled)
    }

    fn batch_size(&self) -> Option<u32> {
        scan_batch_size(self.caller)
    }

    fn begin_scan(&self) -> Self::Observation {
        scan_with_clock(self.caller, self.store.scan_cooperation, MonotonicClock)
    }

    fn hash_head(&self) -> fn(&[u8]) -> [u8; HASH_BYTES] {
        hash_raw
    }

    fn validate_summary<'a>(
        &'a self,
        agent: &'a Agent,
        row: &'a Document,
        session: &'a mut mongodb::ClientSession,
        snapshot: bool,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async move {
            proof::validate_summary(self.store, agent, row, self.caller, session, snapshot)
                .await
                .map(|_| ())
        })
    }

    fn trusted_summary<'a>(
        &'a self,
        agent: &'a Agent,
        row: &'a Document,
        session: &'a mut mongodb::ClientSession,
    ) -> BoxFuture<'a, Result<Option<LogSummary>, TransactionLogError>> {
        Box::pin(proof::trusted_summary(
            self.store,
            agent,
            row,
            self.caller,
            session,
            false,
        ))
    }
}

fn scan_batch_size(caller: ScanCaller) -> Option<u32> {
    (caller == ScanCaller::CommandReconciliation).then_some(COMMAND_SCAN_BATCH_SIZE)
}

pub(in crate::store) async fn scan_collection<F, C: Clock>(
    caller: ScanCaller,
    collection: &mongodb::Collection<Document>,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    options: ScanOptions<C>,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let scan = scan_rows(
        caller,
        collection,
        agent_id,
        last_seq,
        session,
        ScanMode {
            options,
            known_corrupt: false,
        },
        visit,
    );
    measure_evidence_read(EvidenceRead::LegacyScan, scan).await
}

pub(super) async fn scan_corruption(
    caller: ScanCaller,
    collection: &mongodb::Collection<Document>,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    options: ScanOptions,
) -> Result<LogSummary, TransactionLogError> {
    let scan = scan_rows(
        caller,
        collection,
        agent_id,
        last_seq,
        session,
        ScanMode {
            options,
            known_corrupt: true,
        },
        |_| Ok(()),
    );
    measure_evidence_read(EvidenceRead::LegacyScan, scan).await
}

struct ScanMode<C> {
    options: ScanOptions<C>,
    known_corrupt: bool,
}
impl MongoSandboxStore {
    pub(crate) fn with_scan_cooperation(mut self, enabled: bool) -> Self {
        self.scan_cooperation = Policy::enabled(enabled);
        self
    }
}

async fn scan_rows<F, C: Clock>(
    caller: ScanCaller,
    collection: &mongodb::Collection<Document>,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    mode: ScanMode<C>,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let observation = scan_with_clock(caller, mode.options.cooperation, mode.options.clock);
    store_scan::scan_rows::<_, _, CmaReadPort>(
        collection,
        agent_id,
        last_seq,
        session,
        mode.options.settings,
        scan_batch_size(caller),
        mode.known_corrupt,
        observation,
        hash_raw,
        visit,
    )
    .await
}
