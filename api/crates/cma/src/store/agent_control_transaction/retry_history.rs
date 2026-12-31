use super::*;
use crate::store::{
    agent_log_integrity::{
        parse_integrity, scan_complete_log_with_policy, trusted_summary_and_tail_at_head,
        IntegrityFailurePolicy, LogSummary, SemanticCheckpoint, TransactionLogError,
    },
    agent_log_telemetry::ScanCaller,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, AgentLogEntry};
use mongodb::{
    bson::{Document, RawDocumentBuf},
    ClientSession,
};
use std::time::Instant;

pub(super) async fn legacy_history(
    store: &MongoSandboxStore,
    agent: &Agent,
    lease: &ActiveOpLease,
    row: &Document,
    observed_tail: Option<&AgentLogEntry>,
    pending: &[RawDocumentBuf],
    session: &mut ClientSession,
) -> Result<(LogSummary, Option<Instant>), TransactionLogError> {
    let retained_marker = is_capacity_marker(observed_tail);
    let proof = parse_integrity(row).ok().flatten();
    if history_kept(
        pending.len(),
        retained_marker,
        store.bounded_close_retries,
        store.bounded_log_enabled(&agent.id),
        store.retry_audits.recent(agent),
    ) && retained_retry_matches(agent, lease, row, observed_tail, proof.as_ref())
        .map_err(TransactionLogError::Domain)?
    {
        match trusted_summary_and_tail_at_head(store, agent, row, session).await {
            Ok(Some((summary, tail))) => {
                if tail.as_ref() != observed_tail {
                    return Err(TransactionLogError::Domain(
                        SandboxStoreError::SequenceConflict,
                    ));
                }
                return Ok((summary, None));
            }
            Ok(None) | Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_))) => {}
            Err(error) => return Err(error),
        }
    }
    let caller = if legacy_capacity_hint(agent, proof.as_ref(), pending, retained_marker) {
        ScanCaller::CapacitySettlement(lease.op_kind)
    } else {
        ScanCaller::WorkerPublication(lease.op_kind)
    };
    let mut entries = Vec::new();
    let summary = scan_complete_log_with_policy(
        caller,
        store,
        &agent.id,
        agent.conversation.last_seq,
        session,
        IntegrityFailurePolicy::Quarantine,
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    if entries.last() != observed_tail {
        return Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict,
        ));
    }
    let semantic =
        SemanticCheckpoint::from_entries(agent, &entries).map_err(TransactionLogError::Domain)?;
    if !semantic.valid {
        return Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(
            "legacy retry history does not match Agent".into(),
        )));
    }
    Ok((summary.with_semantic(semantic), Some(Instant::now())))
}
