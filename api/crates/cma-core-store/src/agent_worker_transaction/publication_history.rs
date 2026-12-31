//! Read the history of one publication on its own session, and keep it for the next attempt after an abort.
use super::retry_audit::{
    telemetry::{self, CloseRetry, ReadDecision, Verification, WorkerStep},
    RetryAudits,
};
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_segments::{
        log_store::AgentLogs,
        read_observation::{ReadObservation, ReadPort},
        TransactionLogError,
    },
    agent_log_storage::{
        complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
        legacy_proof::trusted_summary,
        scan_telemetry::ScanCaller,
        summary::LogSummary,
        INTEGRITY_FIELD, QUARANTINE_FIELD,
    },
    agent_worker_capacity::{capacity_failure_evidence_matches, publication_capacity},
};
use layer2_core::{
    diagnostic_context::DiagnosticContext,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::{
            agent_cleanup_capacity_retry, validate_agent_repeated_failure, AgentWorkMutation,
            SandboxStoreError, NORMAL_AGENT_LOG_ENTRIES,
        },
        Agent, AgentLogEntry, AgentLogKind,
    },
};
use mongodb::{
    bson::{deserialize_from_document, doc, Document, RawDocumentBuf},
    ClientSession,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    audit_step, bounded_read, close_retry, counts_audit, first_close_failure, history_read,
    history_reader, holds_stop, is_last_entry, marker_need, proof_decision, reuses_attempt,
    work_label, CloseFailure, HistoryRead, HistoryReader, LoggedStep,
};

/// The proved history of one publication. The entries are there only after a complete scan.
pub struct History {
    pub summary: LogSummary,
    pub entries: Vec<AgentLogEntry>,
    pub last: Option<AgentLogEntry>,
    reader: HistoryReader,
    audit_at: Option<Instant>,
    audit_recorded: AtomicBool,
}

impl History {
    // formal: no decision — Store the parts of one read, before any audit is counted.
    fn new(
        reader: HistoryReader,
        summary: LogSummary,
        entries: Vec<AgentLogEntry>,
        last: Option<AgentLogEntry>,
        audit_at: Option<Instant>,
    ) -> Self {
        Self {
            summary,
            entries,
            last,
            reader,
            audit_at,
            audit_recorded: AtomicBool::new(false),
        }
    }

    // Conflict reuse can revisit semantic validation for this same scan.
    // Count its completed audit once, independently of commit certainty.
    // formal: core — Count the completed audit of this history once. | Atomic flag and metrics recorder | Set the flag only for an audited history. | agent_worker_transaction::publication_history::rules::counts_audit
    pub fn audited(&self) {
        let audited = self.audit_at.is_some();
        let counted = audited && self.audit_recorded.swap(true, Ordering::Relaxed);
        if counts_audit(audited, counted) {
            telemetry::record(step(self.reader), Verification::CompletedFull);
        }
    }
}

/// The last history that an aborted attempt proved, with its Agent and stored proof.
#[derive(Default)]
pub struct AttemptHistory {
    validated: Option<(Agent, Vec<u8>, Arc<History>)>,
}

impl AttemptHistory {
    // formal: blocked — Remember the complete audit of a committed attempt, and nothing of another one. | Monotonic clock and Layer 2 Agent | An attempt without an audit records nothing. | publication_history::a_committed_audit_is_remembered
    pub fn committed(&self, audits: &RetryAudits) {
        if let Some((agent, _, history)) = &self.validated {
            if let Some(at) = history.audit_at {
                audits.record(agent, at);
            }
        }
    }
}

/// How the publication was selected.
pub struct Selection<'a> {
    pub ordinary: bool,
    pub repeated_marker: Option<&'a AgentLogEntry>,
    pub reconciles_connection: bool,
}

/// One publication with the Agent row of its transaction and the switches of its store.
pub struct PublishedWork<'a> {
    pub current: &'a Agent,
    pub row: &'a Document,
    pub mutation: &'a AgentWorkMutation,
    pub selection: Selection<'a>,
    pub single_marker: bool,
    pub bounded_retries: bool,
    pub audits: &'a RetryAudits,
}

/// Name the reader for the accounting of its scan.
#[doc(hidden)]
// formal: blocked — Give each reader its scan caller. | ScanCaller of the scan telemetry | The verifier does not see the value; the test names every one. | publication_history::every_reader_has_its_own_scan_caller
pub fn scan_caller(reader: HistoryReader) -> ScanCaller {
    match reader {
        HistoryReader::Conversation => ScanCaller::ConversationPublication,
        HistoryReader::Settlement(kind) => ScanCaller::CapacitySettlement(kind),
        HistoryReader::Publication(kind) => ScanCaller::WorkerPublication(kind),
        HistoryReader::Other => ScanCaller::Other,
    }
}

// formal: core — Name the worker step that a read is counted under. | ScanCaller of the scan telemetry | Name the step of its scan caller first. | agent_worker_transaction::publication_history::rules::audit_step
fn step(reader: HistoryReader) -> WorkerStep<'static> {
    audit_step(reader, scan_caller(reader).worker_step())
}

/// Read the history that this publication continues.
// formal: core — Reuse an aborted attempt, else read the kept summary, else the whole log. | MongoDB driver, BSON, metrics recorder and Layer 2 types | Compare the attempt before the first read, and drop it before the next one. Also decided by publication_history::rules::history_reader, publication_history::rules::close_retry, publication_history::rules::bounded_read, publication_history::rules::reuses_attempt, publication_history::rules::proof_decision and publication_history::rules::is_last_entry. | agent_worker_transaction::publication_history::rules::history_read
pub async fn read<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    work: PublishedWork<'_>,
    cache: &mut AttemptHistory,
    session: &mut ClientSession,
) -> Result<Arc<History>, TransactionLogError> {
    let PublishedWork {
        current,
        row,
        mutation,
        selection,
        single_marker,
        bounded_retries,
        audits,
    } = work;
    let marked = selection.repeated_marker.is_some();
    let cleanup = agent_cleanup_capacity_retry(current, mutation);
    let need = marker_need(cleanup, marked, mutation.agent_logs.len());
    let operation = publication_operation(row, &mutation.holder, mutation.fence);
    let full = capacity_failure_evidence_matches(current, mutation, operation);
    let reader = history_reader(
        selection.reconciles_connection,
        need,
        marked,
        full,
        operation,
    );
    let caller = scan_caller(reader);
    let lease = current.operation_lease();
    let holds = holds_stop(
        lease.map(ActiveOpLease::observe),
        &mutation.holder,
        mutation.fence,
    );
    // This is selection, never mutation authority. The unchanged publication
    // validator and Agent CAS still fence lease, revision, work and identity.
    let first = first_close_failure(CloseFailure {
        ordinary: selection.ordinary,
        single_marker,
        current: current.status,
        next: mutation.agent.status,
        holds_stop: holds,
        same_lease: mutation.agent.operation_lease() == lease,
        entries: current.conversation.last_seq,
        limit: NORMAL_AGENT_LOG_ENTRIES,
        changes_worktree: mutation.worktree.is_some(),
        writes_event: mutation.sandbox_event.is_some(),
        space: publication_capacity(current, mutation),
        logged: logged_step(&mutation.agent_logs),
    });
    // Compare proposals before the switch and audit clock affect verification.
    // The retained marker still has to match in the existing snapshot check.
    let same_marker = selection.repeated_marker.is_some_and(|marker| {
        validate_agent_repeated_failure(current, mutation, marker, Some(marker)).is_ok()
    });
    let retried = close_retry(
        selection.ordinary,
        reader,
        current.status,
        holds,
        first,
        same_marker,
    );
    let selected = bounded_read(
        selection.ordinary,
        retried,
        bounded_retries,
        store.bounded_log_enabled(&current.id),
    );
    let retry = retried.then(|| CloseRetry::observe(bounded_retries, selected.selected));
    let key = selected.bounded.then(|| snapshot_key(row)).transpose()?;
    if let Some(key) = &key {
        if let Some((agent, proof, history)) = &cache.validated {
            if reuses_attempt(agent == current, proof == key, history.reader == reader) {
                if need.repeat {
                    telemetry::record(step(reader), Verification::SkippedConflictReuse);
                }
                telemetry::read(step(reader), retry, ReadDecision::ConflictReuse);
                tracing::debug!(
                    operation = caller.worker_step(),
                    "Reused Agent history after aborted publication"
                );
                return Ok(Arc::clone(history));
            }
        }
    }
    cache.validated = None;
    let recent = selected.bounded && !first && need.repeat && audits.recent(current);
    let planned = history_read(
        selection.ordinary,
        first,
        need.repeat,
        recent,
        bounded_retries,
        selected,
    );
    let history = DiagnosticContext::current()
        .with_worker(work_label(reader))
        .with_phase(caller.worker_step())
        .scope(async {
            match planned {
                HistoryRead::Kept => {
                    let proof =
                        Box::pin(trusted_summary(store, current, row, caller, session, false))
                            .await;
                    if proof.is_err() {
                        telemetry::read(step(reader), retry, ReadDecision::ProofError);
                    }
                    if let Some(summary) = proof? {
                        let last = if need.last {
                            let result = last_entry(store, current, session).await;
                            if let (Err(_), Some(retry)) = (&result, retry) {
                                retry.verification(ReadDecision::ProofError);
                            }
                            result?
                        } else {
                            None
                        };
                        if need.repeat {
                            telemetry::record(step(reader), Verification::SkippedProof);
                        }
                        let same = last.as_ref() == selection.repeated_marker;
                        let decision = proof_decision(retry.is_some(), marked, same);
                        telemetry::read(step(reader), retry, decision);
                        return Ok::<_, TransactionLogError>(History::new(
                            reader,
                            summary,
                            vec![],
                            last,
                            None,
                        ));
                    }
                    if need.repeat {
                        telemetry::fallback(step(reader), current, row)
                            .map_err(TransactionLogError::Domain)?;
                    }
                    telemetry::read(step(reader), retry, ReadDecision::ProofFallback);
                }
                HistoryRead::Complete(reason) => telemetry::read(step(reader), retry, reason),
            }
            // Audit age is process-local, so restart and eviction force a complete
            // verification. First failures, effects and untrusted proofs retain it.
            let audit_at = need.repeat.then(Instant::now);
            let mut entries = Vec::new();
            let mut last = None;
            let keep = |entry: AgentLogEntry| {
                entries.push(entry.clone());
                if is_last_entry(need, entry.seq, current.conversation.last_seq) {
                    last = Some(entry);
                }
                Ok(())
            };
            let summary = complete(
                store,
                caller,
                &current.id,
                current.conversation.last_seq,
                session,
                CompleteScanOptions {
                    snapshot: false,
                    failure_policy: IntegrityFailurePolicy::Quarantine,
                },
                keep,
            )
            .await?;
            Ok(History::new(reader, summary, entries, last, audit_at))
        })
        .await?;
    let history = Arc::new(history);
    if let Some(key) = key {
        cache.validated = Some((current.clone(), key, Arc::clone(&history)));
    }
    Ok(history)
}

/// Attribution uses the persisted claim from the same transaction snapshot.
// formal: core — Name the stored operation that this holder publishes for. | BSON document and Layer 2 lease | A missing or undecodable lease names no operation. | agent_worker_transaction::publication_history::rules::publication_operation
pub fn publication_operation(row: &Document, holder: &str, fence: u64) -> Option<MajorOpKind> {
    let lease = row.get_document("op_lease").ok()?.clone();
    let lease: ActiveOpLease = deserialize_from_document(lease).ok()?;
    rules::publication_operation(&lease.observe(), holder, fence)
}

/// Borrow the only entry of a publication when it has the free form of a work step.
#[doc(hidden)]
// formal: blocked — Borrow the type and the step of a single historical entry. | Layer 2 log event with a JSON payload | Another number of entries and every other event give nothing. | publication_history::only_a_single_historical_entry_is_a_step
pub fn logged_step(logs: &[AgentLogKind]) -> Option<LoggedStep<'_>> {
    match logs {
        [AgentLogKind::Historical { payload, .. }] => Some(LoggedStep {
            kind: payload["type"].as_str(),
            step: payload["step"].as_str(),
        }),
        _ => None,
    }
}

/// Copy the stored proof, the quarantine and the lease that a reused attempt must still find.
#[doc(hidden)]
// formal: blocked — Encode the three stored fields. | BSON document | An absent field and a null field stay different. | publication_history::a_stored_proof_is_compared_with_its_absent_fields
pub fn snapshot_key(row: &Document) -> Result<Vec<u8>, SandboxStoreError> {
    let mut proof = Document::new();
    for field in [INTEGRITY_FIELD, QUARANTINE_FIELD, "op_lease"] {
        // Absence and BSON null are distinct: even a null quarantine blocks trust.
        if let Some(value) = row.get(field) {
            proof.insert(field, value.clone());
        }
    }
    proof
        .to_vec()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

// formal: no decision — Read and decode the entry at the head of the Agent on the caller's session.
async fn last_entry<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    session: &mut ClientSession,
) -> Result<Option<AgentLogEntry>, TransactionLogError> {
    let mut read = P::find(store.agent_log.name());
    let raw = store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .find_one(doc! {"_id": log_id(&current.id, current.conversation.last_seq)})
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    if let Some(raw) = &raw {
        read.document(raw.as_bytes().len());
    }
    read.complete();
    raw.as_ref()
        .map(|raw| {
            let row = Document::try_from(raw)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            read_entry(&row)
        })
        .transpose()
        .map_err(TransactionLogError::Domain)
}
