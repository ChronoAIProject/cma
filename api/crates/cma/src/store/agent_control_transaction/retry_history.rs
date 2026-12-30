use cma_core_store::control_retry_history::rules::{
    marker_matches, retry_append, reuse_summary, witness_matches, Append, ExpectedMarker,
    StoredMarker, Trusted,
};

use super::*;
use crate::store::{
    agent_log_integrity::{
        parse_integrity, scan_complete_log_with_policy, trusted_summary_and_tail_at_head,
        IntegrityFailurePolicy, LogSummary, SemanticCheckpoint, TransactionLogError,
    },
    agent_log_segments::publication,
    agent_log_telemetry::ScanCaller,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, AgentLogEntry, AgentLogKind, TypedFailure};
use mongodb::{
    bson::{Bson, Document, RawDocumentBuf},
    ClientSession,
};
use std::time::Instant;

// formal: core — Reuse the exact retained failure or append at the next sequence. | control_retry_history::rules::retry_append
pub(super) fn retry_logs(
    agent: &Agent,
    next: &mut Agent,
    lease: &ActiveOpLease,
    observed_tail: Option<&AgentLogEntry>,
    failure_class: &str,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let same = observed_tail.is_some_and(|tail| {
        tail.agent_id == agent.id && tail.seq == agent.conversation.last_seq
            && matches!(&tail.kind, AgentLogKind::ControlOperationFailed {
                op_kind, op_id, originating_fence, failure,
            } if *op_kind == lease.op_kind && op_id == &lease.op_id
                && *originating_fence == lease.originating_fence() && failure.class == failure_class)
    });
    let sequence = match retry_append(same, agent.conversation.last_seq) {
        Append::AlreadyRecorded => return Ok(Vec::new()),
        Append::At(sequence) => sequence,
        Append::Exhausted => return Err(SandboxStoreError::SequenceConflict),
    };
    let detail = match failure_class {
        layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD => {
            layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD_DETAIL
        }
        layer2_core::sandbox::store::AGENT_RUNTIME_STARTUP_HOLD => {
            layer2_core::sandbox::store::AGENT_RUNTIME_STARTUP_HOLD_DETAIL
        }
        _ => "The cleanup receiver refused the numbered operation. Cleanup remains pending.",
    };
    next.conversation.last_seq = sequence;
    Ok(vec![AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: next.conversation.last_seq,
        appended_at: next.updated_at.clone(),
        kind: AgentLogKind::ControlOperationFailed {
            op_kind: lease.op_kind,
            op_id: lease.op_id.clone(),
            originating_fence: lease.originating_fence(),
            failure: TypedFailure {
                class: failure_class.into(),
                detail: detail.into(),
            },
        },
    }])
}

// The same guarded publication binds the normalized observed marker and its raw
// head hash. Any missing or changed witness requires a complete scan.
// formal: core — Validate the stored marker before comparing the two retained witnesses. | control_retry_history::rules::marker_matches | control_retry_history::rules::witness_matches
fn retained_retry_hash_matches(
    agent: &Agent,
    lease: &ActiveOpLease,
    row: &Document,
    observed: Option<&AgentLogEntry>,
) -> Result<bool, SandboxStoreError> {
    let (Some(tail), Ok(retry), Some(proof)) = (
        observed,
        row.get_document(RETRY_FIELD),
        parse_integrity(row).ok().flatten(),
    ) else {
        return Ok(false);
    };
    let sequence = signed(agent.conversation.last_seq, "retry sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    if !marker_matches(
        ExpectedMarker {
            operation: lease.op_id.as_str(),
            fence: i64::try_from(lease.originating_fence()).ok(),
            sequence,
        },
        StoredMarker {
            operation: retry.get_str("operation_id").ok(),
            fence: retry.get_i64("originating_fence").ok(),
            sequence: retry.get_i64("published_tail_seq").ok(),
        },
    ) {
        return Ok(false);
    }
    let normalized = retry.get("published_tail_digest")
        == Some(&Bson::Binary(publication::result_digest(tail)?));
    let raw = normalized
        && retry
            .get_binary_generic("published_raw_tail_hash")
            .is_ok_and(|hash| hash.as_slice() == proof.head_hash);
    Ok(witness_matches(
        normalized,
        raw,
        agent.conversation.last_seq,
        proof.head_seq,
    ))
}

// formal: core — Reuse only an exact trusted summary, or scan the complete current history. | control_retry_history::rules::reuse_summary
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
    let repeated = pending.is_empty() || retained_marker;
    if repeated
        && store.bounded_close_retries
        && store.bounded_log_enabled(&agent.id)
        && store.retry_audits.recent(agent)
        && retained_retry_hash_matches(agent, lease, row, observed_tail)
            .map_err(TransactionLogError::Domain)?
    {
        let retained = match trusted_summary_and_tail_at_head(store, agent, row, session).await {
            Ok(found) => found.map(|(summary, tail)| (tail.as_ref() == observed_tail, summary)),
            Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_))) => None,
            Err(error) => return Err(error),
        };
        match reuse_summary(retained) {
            Trusted::Reuse(summary) => return Ok((summary, None)),
            Trusted::Conflict => {
                return Err(TransactionLogError::Domain(
                    SandboxStoreError::SequenceConflict,
                ))
            }
            Trusted::Scan => {}
        }
    }
    let caller = if legacy_capacity_hint(agent, row, pending, retained_marker) {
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
