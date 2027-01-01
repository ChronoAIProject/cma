//! Prove the legacy history of a retried Stop or Delete on the session of its publication.
use super::{
    is_capacity_marker, legacy_capacity_hint, retained_retry_matches, rules::history_usable,
};
use crate::{
    agent_log_segments::{log_store::AgentLogs, read_observation::ReadPort, TransactionLogError},
    agent_log_storage::{
        complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
        legacy_proof::{proof_result, trusted_summary_and_tail_at_head},
        parse_integrity,
        scan_telemetry::ScanCaller,
        summary::LogSummary,
    },
    agent_worker_transaction::retry_audit::RetryAudits,
};
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::SandboxStoreError, Agent, AgentLogCheckpoint, AgentLogEntry,
};
use mongodb::{
    bson::{Document, RawDocumentBuf},
    ClientSession,
};
use std::time::Instant;

#[doc(hidden)]
pub mod rules;
use rules::{history_end, kept_step, scan_reason, HistoryEnd, KeptStep};

/// One retry with the Agent row and the end of the log that its transaction read.
pub struct RetriedControl<'a> {
    pub agent: &'a Agent,
    pub lease: &'a ActiveOpLease,
    pub row: &'a Document,
    pub observed_tail: Option<&'a AgentLogEntry>,
    pub pending: &'a [RawDocumentBuf],
    /// The switch for bounded retries.
    pub bounded: bool,
    /// The complete audits that this process made.
    pub audits: &'a RetryAudits,
}

/// Prove the history up to the observed end. A complete audit also returns the time of its end.
// formal: core — Use the kept summary of a recently audited log, else read the whole log. | MongoDB driver, BSON and Layer 2 checkpoint | Read the kept summary before the scan and check the entries only behind the observed end. Also decided by agent_control_retry::rules::history_usable, agent_control_retry::history::rules::scan_reason and agent_control_retry::history::rules::history_end. | agent_control_retry::history::rules::kept_step
pub async fn legacy_history<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    retry: RetriedControl<'_>,
    session: &mut ClientSession,
) -> Result<(LogSummary, Option<Instant>), TransactionLogError> {
    let RetriedControl {
        agent,
        lease,
        row,
        observed_tail,
        pending,
        bounded,
        audits,
    } = retry;
    let moved = || TransactionLogError::Domain(SandboxStoreError::SequenceConflict);
    let retained_marker = is_capacity_marker(observed_tail);
    let proof = parse_integrity(row).ok().flatten();
    let usable = history_usable(
        pending.len(),
        retained_marker,
        bounded,
        store.bounded_log_enabled(&agent.id),
        audits.recent(agent),
        || retained_retry_matches(agent, lease, row, observed_tail, proof.as_ref()),
    );
    if usable.map_err(TransactionLogError::Domain)? {
        let kept = trusted_summary_and_tail_at_head(store, agent, row, session).await;
        let same_end = matches!(&kept, Ok(Some((_, tail))) if tail.as_ref() == observed_tail);
        match (kept_step(proof_result(&kept), same_end), kept.transpose()) {
            (KeptStep::Moved, _) => return Err(moved()),
            (KeptStep::Answer, Some(kept)) => return kept.map(|(summary, _)| (summary, None)),
            (KeptStep::Answer | KeptStep::Scan, _) => {}
        }
    }
    let caller = scan_reason(
        legacy_capacity_hint(agent, proof.as_ref(), pending, retained_marker),
        ScanCaller::CapacitySettlement(lease.op_kind),
        ScanCaller::WorkerPublication(lease.op_kind),
    );
    let mut entries = Vec::new();
    let keep = |entry: AgentLogEntry| {
        entries.push(entry);
        Ok(())
    };
    let summary = complete(
        store,
        caller,
        &agent.id,
        agent.conversation.last_seq,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        keep,
    )
    .await?;
    let same_end = entries.last() == observed_tail;
    let checked = same_end
        .then(|| AgentLogCheckpoint::from_entries(agent, &entries))
        .transpose()
        .map_err(TransactionLogError::Domain)?
        .map(|semantic| {
            let valid = semantic.valid;
            (semantic, valid)
        });
    match history_end(same_end, checked) {
        HistoryEnd::Proved(semantic) => Ok((summary.with_semantic(semantic), Some(Instant::now()))),
        HistoryEnd::Moved => Err(moved()),
        HistoryEnd::Invalid => Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(
            "legacy retry history does not match Agent".into(),
        ))),
    }
}
