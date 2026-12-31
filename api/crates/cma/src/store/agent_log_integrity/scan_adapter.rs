//! Bind the original CMA observations and transactions to Core Store scans.
use super::*;
use crate::store::{
    agent_log_segments::source_keys::CmaReadPort,
    agent_log_telemetry::scan_with_clock,
    cooperative_budget::Policy,
    execution_sections::{Clock, MonotonicClock},
    task_audit::{measure_evidence_read, EvidenceRead},
};
use cma_core_store::agent_log_storage::{
    complete_scan::{self, CompleteScanOptions},
    scan as store_scan,
    scan_options::{ScanOptions as StoreScanOptions, COMPLETE_SCAN_BATCH},
    scan_telemetry::rules::scan_batch,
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
    complete_scan::complete(
        store.logs(),
        caller,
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
    complete_scan::complete(
        store.logs(),
        caller,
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
    complete_scan::publication_summary(store.logs(), caller, agent, row, session).await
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
        caller, collection, agent_id, last_seq, session, options, visit,
    );
    measure_evidence_read(EvidenceRead::LegacyScan, scan).await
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
    options: ScanOptions<C>,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let observation = scan_with_clock(caller, options.cooperation, options.clock);
    store_scan::scan_rows::<_, _, CmaReadPort>(
        collection,
        agent_id,
        last_seq,
        session,
        options.settings,
        scan_batch(caller, COMPLETE_SCAN_BATCH),
        false,
        observation,
        hash_raw,
        visit,
    )
    .await
}
