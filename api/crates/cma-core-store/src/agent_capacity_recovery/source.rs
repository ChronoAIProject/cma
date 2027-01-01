//! Keep the legacy path explicit while segmented consumers require S1 proof.
use super::{
    agent_fence::agent_envelope_filter,
    checkpoint_source::{recovery_checkpoint_proved, recovery_checkpoint_required},
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_log_segments::{
        capture::{self, CapturedLog},
        log_store::AgentLogs,
        read_format,
        read_observation::ReadPort,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::rules::stored_exactly,
        TransactionLogError,
    },
    agent_log_storage::legacy_proof::rules::{agent_unchanged, reads_legacy},
    agent_stop_evidence::rules::required_value,
    conversation_checkpoint_storage as checkpoint,
};
use layer2_core::{
    sandbox::{
        agent_capacity_recovery::{
            state::RecoveryRequest, CapacityRecoveryContext, CapacityRecoveryPlan,
        },
        store::SandboxStoreError,
        Agent, AgentLogEntry, AgentLogKind, AgentStatus,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use sha2::{Digest, Sha256};

#[doc(hidden)]
pub mod rules;
use rules::{segment_route_evidence, single_anchor, terminal_rows};

/// Both the preflight and final publication must prove the source from their
/// own transaction. A status transition alone carries no failure identity.
// formal: core — Plan the recovery only from the one captured anchor and, for a failure, from the checkpoint that wrote it. | MongoDB driver, BSON, SHA-256 and Layer 2 plan | Read every row of the receipt again in the captured transaction, in batches of the original size. Also decided by agent_capacity_recovery::checkpoint_source::recovery_checkpoint_required, agent_capacity_recovery::checkpoint_source::recovery_checkpoint_proved, agent_capacity_recovery::source::rules::terminal_rows, agent_log_segments::writer_commit::rules::stored_exactly. | agent_capacity_recovery::source::rules::single_anchor
pub async fn recovery_plan<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    context: &CapacityRecoveryContext<'_>,
    captured: &CapturedLog<TransactionIdentity>,
    request: &RecoveryRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<(CapacityRecoveryPlan, Option<[u8; 32]>), TransactionLogError> {
    let anchors =
        capture::points_transaction(store, captured, &[request.failure_seq], scope).await?;
    let anchor = single_anchor(&anchors).ok_or(SandboxStoreError::Conflict)?;
    if !recovery_checkpoint_required(status_change(&anchor.kind)) {
        let plan = context
            .plan(anchor, &request.requested_at)
            .map_err(|_| SandboxStoreError::Conflict)?;
        return Ok((plan, None));
    }

    let row = current_row_scoped(store, context.agent, scope).await?;
    let receipt = checkpoint::read(&row)?.ok_or(SandboxStoreError::Conflict)?;
    let appended = receipt.outcome.appended.as_slice();
    let (failed, status) = terminal_rows(appended.len()).ok_or(SandboxStoreError::Conflict)?;
    let (prefix, failed, status) = (&appended[..failed], &appended[failed], &appended[status]);
    let turn_sequence = failed_turn(&failed.kind).ok_or(SandboxStoreError::Conflict)?;
    let recorded = stored_exactly(Some(status), anchor, <AgentLogEntry as PartialEq>::eq);
    let of_agent = || receipt.matches(context.agent);
    if !recovery_checkpoint_proved(recorded, of_agent, turn_sequence, appended[0].seq) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let sequences: Vec<_> = std::iter::once(turn_sequence)
        .chain(prefix.iter().map(|entry| entry.seq))
        .chain(std::iter::once(failed.seq))
        .collect();
    let mut entries = Vec::with_capacity(sequences.len() + 1);
    for batch in sequences.chunks(32) {
        entries.extend(capture::points_transaction(store, captured, batch, scope).await?);
    }
    entries.push(anchor.clone());
    let plan = context
        .plan_conversation(anchor, &receipt, &entries, &request.requested_at)
        .map_err(|_| SandboxStoreError::Conflict)?;
    // A checkpoint can change without advancing the public Agent head.
    // Keep only its digest across bootstrap, never its private contents.
    let bytes = serde_json::to_vec(&receipt).map_err(|_| SandboxStoreError::Conflict)?;
    Ok((plan, Some(Sha256::digest(bytes).into())))
}

#[doc(hidden)]
// formal: blocked — Read the new status of a status change and nothing from any other event. | layer2_core AgentLogKind | The boundary case covers every event. | recovery_source::only_a_status_change_has_a_new_status
pub fn status_change(kind: &AgentLogKind) -> Option<AgentStatus> {
    match kind {
        AgentLogKind::StatusChanged { to, .. } => Some(*to),
        _ => None,
    }
}

#[doc(hidden)]
// formal: blocked — Read the turn of a failed turn and nothing from any other event. | layer2_core AgentLogKind | The boundary case covers every event. | recovery_source::only_a_failed_turn_names_its_turn
pub fn failed_turn(kind: &AgentLogKind) -> Option<u64> {
    match kind {
        AgentLogKind::TurnFailed { turn_sequence, .. } => Some(*turn_sequence),
        _ => None,
    }
}

/// Dispatch hint only. The selected transaction still validates every envelope;
/// concurrent adoption makes the legacy path refuse, never read a v2 lifetime.
// formal: core — Use the segmented route only for a returned row of the exact Sandbox with a format or a non-legacy schema. | MongoDB driver and BSON | Apply the original filter before judging the returned fields. | agent_capacity_recovery::source::rules::segment_route_evidence
pub async fn sandbox_uses_segments<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &SandboxId,
) -> Result<bool, TransactionLogError> {
    let row = store
        .agents
        .find_one(doc! {
            "sandbox_id": id.as_str(),
            "$or": [
                {"agent_log_format": {"$exists": true}},
                {"document_schema_version": {"$ne": 1_i64}},
            ],
        })
        .projection(
            doc! {"sandbox_id": 1_i32, "agent_log_format": 1_i32, "document_schema_version": 1_i32},
        )
        .await
        .map_err(TransactionLogError::Driver)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let legacy = match row.get("document_schema_version") {
        Some(mongodb::bson::Bson::Int32(version)) => *version == 1,
        Some(mongodb::bson::Bson::Int64(version)) => *version == 1,
        Some(mongodb::bson::Bson::Double(version)) => *version == 1.0,
        _ => false,
    };
    if segment_route_evidence(
        id.as_str(),
        row.get_str("sandbox_id").ok(),
        row.contains_key("agent_log_format"),
        legacy,
    ) {
        Ok(true)
    } else {
        Err(SandboxStoreError::Corrupt("invalid segmented recovery route evidence".into()).into())
    }
}

/// The caller already owns a transaction. A segmented capture failure is never
/// converted to None: only a positively identified legacy envelope selects the
/// unchanged legacy validator. The same session binds envelope and aggregate.
// formal: core — A caller without an exclusive scope gets nothing for a legacy log and a refusal for a segmented one. | MongoDB driver and BSON | Read and compare the Agent on the caller's session first. | agent_log_storage::legacy_proof::rules::reads_legacy
pub async fn capture_segmented<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<CapturedLog<TransactionIdentity>>, TransactionLogError> {
    let row = current_row(store, agent, session).await?;
    if reads_legacy(read_format(&row)?.as_ref()) {
        return Ok(None);
    }
    // A raw session cannot establish a transaction stamp, even if its caller
    // already started a transaction. Only the scoped entry can capture v2.
    Err(SandboxStoreError::Unavailable(
        "segmented recovery consumer requires an exclusive transaction scope".into(),
    )
    .into())
}

// formal: core — Capture the segmented log of the unchanged Agent and nothing for a legacy one. | MongoDB driver and BSON | Read the Agent and its log in the exclusive transaction. | agent_log_storage::legacy_proof::rules::reads_legacy
pub async fn capture_segmented_scoped<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<CapturedLog<TransactionIdentity>>, TransactionLogError> {
    let row = current_row_scoped(store, agent, scope).await?;
    if reads_legacy(read_format(&row)?.as_ref()) {
        return Ok(None);
    }
    capture::capture_transaction(store, agent, scope)
        .await
        .map(Some)
}

// formal: core — Read the row of the Agent, which has to be there. | MongoDB driver | Read it on the caller's session and hand it to the comparison. | agent_stop_evidence::rules::required_value
async fn current_row<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Document, TransactionLogError> {
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let row = required_value(row, SandboxStoreError::NotFound)?;
    validate_row::<P>(agent, row)
}

// formal: core — Read the row of the Agent, which has to be there. | MongoDB driver | Read it on the caller's transaction and hand it to the comparison. | agent_stop_evidence::rules::required_value
async fn current_row_scoped<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Document, TransactionLogError> {
    let row = scope
        .find_one(store.agents, doc! {"_id": agent.id.as_str()})
        .await
        .map_err(TransactionLogError::Driver)?;
    let row = required_value(row, SandboxStoreError::NotFound)?;
    validate_row::<P>(agent, row)
}

// formal: core — Keep only the row of the unchanged Agent with a known format. | BSON and Layer 2 Agent | Compare the whole decoded Agent before the format is read. | agent_log_storage::legacy_proof::rules::agent_unchanged
fn validate_row<R: ReadPort>(
    agent: &Agent,
    row: Document,
) -> Result<Document, TransactionLogError> {
    if !agent_unchanged(&R::read_agent(&row)?, agent, <Agent as PartialEq>::eq) {
        return Err(SandboxStoreError::Conflict.into());
    }
    read_format(&row)?;
    Ok(row)
}

/// Exact envelope fences support both formats; a blanket schema-v1 predicate
/// would refuse every segmented Agent after a successful capture.
// formal: no decision — Render the fence of the row that was read on the caller's session.
pub async fn fence_filter<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Document, TransactionLogError> {
    let row = current_row(store, agent, session).await?;
    Ok(envelope_filter::<P>(agent, &row)?)
}

// formal: no decision — Render the fence of the row that was read in the exclusive transaction.
pub async fn fence_filter_scoped<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Document, TransactionLogError> {
    let row = current_row_scoped(store, agent, scope).await?;
    Ok(envelope_filter::<P>(agent, &row)?)
}

// formal: core — Render the fence only for the row of the unchanged Agent. | BSON and Layer 2 Agent | Compare the whole decoded Agent, then keep its original envelope fields. | agent_log_storage::legacy_proof::rules::agent_unchanged
pub fn envelope_filter<R: ReadPort>(
    agent: &Agent,
    row: &Document,
) -> Result<Document, SandboxStoreError> {
    if !agent_unchanged(&R::read_agent(row)?, agent, <Agent as PartialEq>::eq) {
        return Err(SandboxStoreError::Conflict);
    }
    agent_envelope_filter(agent, row)
}

// formal: core — Raise the named fence of the unchanged Agent and require its one row. | MongoDB driver | Render the filter from the row on the same session. | agent_access_requests::worker_rules::exactly_one_match
pub async fn fence_agent<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    field: &str,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let filter = fence_filter(store, agent, session).await?;
    let result = store
        .agents
        .update_one(filter, doc! {"$inc": {field: 1_i64}})
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    if !exactly_one_match(result.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}
