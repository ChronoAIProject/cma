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

pub(super) fn retry_logs(
    agent: &Agent,
    next: &mut Agent,
    lease: &ActiveOpLease,
    observed_tail: Option<&AgentLogEntry>,
    failure_class: &str,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    use cma_core_store::operation_rules::control_retry_rules::{
        control_retry_log, RetryFailure, RetryFailureDetail, RetryLogPlan,
    };

    let failure = RetryFailure {
        agent: agent.id.as_str(),
        sequence: agent.conversation.last_seq,
        kind: lease.op_kind,
        operation: &lease.op_id,
        origin: lease.originating_fence(),
        class: failure_class,
    };
    let tail = observed_tail.and_then(|tail| match &tail.kind {
        AgentLogKind::ControlOperationFailed {
            op_kind,
            op_id,
            originating_fence,
            failure,
        } => Some(RetryFailure {
            agent: tail.agent_id.as_str(),
            sequence: tail.seq,
            kind: *op_kind,
            operation: op_id,
            origin: *originating_fence,
            class: &failure.class,
        }),
        _ => None,
    });
    let (sequence, detail) = match control_retry_log(failure, tail) {
        RetryLogPlan::KeepHistory => return Ok(Vec::new()),
        RetryLogPlan::SequenceExhausted => return Err(SandboxStoreError::SequenceConflict),
        RetryLogPlan::Append { sequence, detail } => (sequence, detail),
    };
    next.conversation.last_seq = sequence;
    let detail = match detail {
        RetryFailureDetail::LedgerHold => {
            layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD_DETAIL
        }
        RetryFailureDetail::StartupHold => {
            layer2_core::sandbox::store::AGENT_RUNTIME_STARTUP_HOLD_DETAIL
        }
        RetryFailureDetail::ReceiverRefused => {
            "The cleanup receiver refused the numbered operation. Cleanup remains pending."
        }
    };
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
// formal: blocked — Decode the exact retry receipt, produce its digest after qualification and compare the stored head. | BSON and result digest codec | control_retry_digest_read selects the original inputs and control_retry_hash_matches requires both hashes and the exact head sequence. | store::agent_control_transaction::retry_history::tests::retained_retry_requires_the_exact_raw_head_and_bson_subtypes
fn retained_retry_hash_matches(
    agent: &Agent,
    lease: &ActiveOpLease,
    row: &Document,
    observed: Option<&AgentLogEntry>,
) -> Result<bool, SandboxStoreError> {
    use cma_core_store::operation_rules::control_retry_rules::{
        control_retry_digest_read, control_retry_hash_matches, RetainedRetryReceipt,
        RetryDigestRead,
    };

    let receipt = row
        .get_document(RETRY_FIELD)
        .ok()
        .map(|retry| RetainedRetryReceipt {
            row: retry,
            operation: retry.get_str("operation_id").ok(),
            origin: retry.get_i64("originating_fence").ok(),
            sequence: retry.get_i64("published_tail_seq").ok(),
        });
    let proof = parse_integrity(row).ok().flatten();
    let (tail, retry, proof) = match control_retry_digest_read(
        &lease.op_id,
        lease.originating_fence(),
        agent.conversation.last_seq,
        observed,
        receipt,
        proof,
    ) {
        RetryDigestRead::DoesNotMatch => return Ok(false),
        RetryDigestRead::SequenceCorrupt => {
            return Err(SandboxStoreError::Corrupt(
                "retry sequence exceeds the BSON integer range".into(),
            ));
        }
        RetryDigestRead::Compare {
            tail,
            row,
            integrity,
        } => (tail, row, integrity),
    };
    let stored = retry.get("published_tail_digest");
    let expected = publication::result_digest(tail)?;
    let stored_digest = match stored {
        Some(Bson::Binary(value)) => {
            Some((value.subtype == expected.subtype, value.bytes.as_slice()))
        }
        _ => None,
    };
    let stored_hash = retry
        .get_binary_generic("published_raw_tail_hash")
        .ok()
        .map(Vec::as_slice);
    Ok(control_retry_hash_matches(
        stored_digest,
        &expected.bytes,
        stored_hash,
        &proof.head_hash,
        proof.head_seq,
        agent.conversation.last_seq,
    ))
}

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
        match trusted_summary_and_tail_at_head(store.logs(), agent, row, session).await {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    use cma_core_store::agent_log_storage::{LogIntegrity, INTEGRITY_FIELD};
    use layer2_core::sandbox::{lifecycle::MajorOpKind, AgentLogCheckpoint};
    use mongodb::bson::{spec::BinarySubtype, Binary};

    #[test]
    fn retained_retry_requires_the_exact_raw_head_and_bson_subtypes() {
        let parent = active_sandbox("sbx_retry");
        let agent = ready_agent(&parent, "agt_retry");
        let lease = ActiveOpLease::successor(
            None,
            "delete-retry".into(),
            MajorOpKind::DeleteAgent,
            "worker".into(),
            1_000,
        )
        .unwrap();
        let tail = AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: agent.conversation.last_seq,
            appended_at: agent.updated_at.clone(),
            kind: AgentLogKind::ControlOperationFailed {
                op_kind: lease.op_kind,
                op_id: lease.op_id.clone(),
                originating_fence: lease.originating_fence(),
                failure: TypedFailure {
                    class: "agent_cleanup_receiver_unavailable".into(),
                    detail: "fixture refusal".into(),
                },
            },
        };
        let head_hash = [17; 32];
        let integrity = LogIntegrity {
            head_seq: tail.seq,
            entry_count: tail.seq,
            encoded_bytes: 0,
            head_hash,
            bound_agent_revision: agent.revision,
            history_identity: [23; 32],
            semantic: AgentLogCheckpoint::empty(),
        };
        let mut digest = publication::result_digest(&tail).unwrap();
        let mut row = doc! {
            (INTEGRITY_FIELD): integrity.to_document().unwrap(),
            (RETRY_FIELD): {
                "operation_id": &lease.op_id,
                "originating_fence": i64::try_from(lease.originating_fence()).unwrap(),
                "published_tail_seq": i64::try_from(tail.seq).unwrap(),
                "published_tail_digest": digest.clone(),
                "published_raw_tail_hash": Binary {
                    subtype: BinarySubtype::Generic,
                    bytes: head_hash.to_vec(),
                },
            },
        };
        let check =
            |row: &Document| retained_retry_hash_matches(&agent, &lease, row, Some(&tail)).unwrap();
        assert!(check(&row));

        let mut raw_hash = Binary {
            subtype: BinarySubtype::Generic,
            bytes: head_hash.to_vec(),
        };
        raw_hash.bytes[0] ^= 1;
        row.get_document_mut(RETRY_FIELD)
            .unwrap()
            .insert("published_raw_tail_hash", raw_hash.clone());
        assert!(!check(&row));

        raw_hash.bytes[0] ^= 1;
        raw_hash.subtype = BinarySubtype::BinaryOld;
        row.get_document_mut(RETRY_FIELD)
            .unwrap()
            .insert("published_raw_tail_hash", raw_hash.clone());
        assert!(!check(&row));

        raw_hash.subtype = BinarySubtype::Generic;
        digest.subtype = BinarySubtype::BinaryOld;
        let retry = row.get_document_mut(RETRY_FIELD).unwrap();
        retry.insert("published_raw_tail_hash", raw_hash);
        retry.insert("published_tail_digest", digest);
        assert!(!check(&row));
    }
}
