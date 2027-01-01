//! Keep the legacy path explicit while segmented consumers require S1 proof.
use cma_core_store::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_capacity_recovery::{
        agent_fence::recovery_agent_fence_filter,
        checkpoint_source::{recovery_checkpoint_proved, recovery_checkpoint_required},
    },
    agent_log_segments::writer_plan::SourceFormat,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::{
        state::RecoveryRequest, CapacityRecoveryContext, CapacityRecoveryPlan,
    },
    store::SandboxStoreError,
    Agent, AgentLogKind,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use sha2::{Digest, Sha256};

use crate::store::{
    agent_conversation_store::checkpoint,
    agent_log_integrity::TransactionLogError,
    agent_log_segments::{
        capture::{self, CapturedFormat, CapturedLog},
        read_format,
        transaction_scope::TransactionScope,
    },
    agents::read_agent,
    sandbox_mongo::{signed, MongoSandboxStore},
};

/// Both the preflight and final publication must prove the source from their
/// own transaction. A status transition alone carries no failure identity.
pub(super) async fn recovery_plan(
    store: &MongoSandboxStore,
    context: &CapacityRecoveryContext<'_>,
    captured: &CapturedLog,
    request: &RecoveryRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<(CapacityRecoveryPlan, Option<[u8; 32]>), TransactionLogError> {
    let anchors =
        capture::points_transaction(store.logs(), captured, &[request.failure_seq], scope).await?;
    let [anchor] = anchors.as_slice() else {
        return Err(SandboxStoreError::Conflict.into());
    };
    let status_change = match &anchor.kind {
        AgentLogKind::StatusChanged { to, .. } => Some(*to),
        _ => None,
    };
    if !recovery_checkpoint_required(status_change) {
        let plan = context
            .plan(anchor, &request.requested_at)
            .map_err(|_| SandboxStoreError::Conflict)?;
        return Ok((plan, None));
    }

    let row = current_row_scoped(store, context.agent, scope).await?;
    let receipt = checkpoint::read(&row)?.ok_or(SandboxStoreError::Conflict)?;
    let [prefix @ .., failed, status] = receipt.outcome.appended.as_slice() else {
        return Err(SandboxStoreError::Conflict.into());
    };
    let AgentLogKind::TurnFailed { turn_sequence, .. } = failed.kind else {
        return Err(SandboxStoreError::Conflict.into());
    };
    if !recovery_checkpoint_proved(
        status == anchor,
        || receipt.matches(context.agent),
        turn_sequence,
        receipt.outcome.appended[0].seq,
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let sequences: Vec<_> = std::iter::once(turn_sequence)
        .chain(prefix.iter().map(|entry| entry.seq))
        .chain(std::iter::once(failed.seq))
        .collect();
    let mut entries = Vec::with_capacity(sequences.len() + 1);
    for batch in sequences.chunks(32) {
        entries.extend(capture::points_transaction(store.logs(), captured, batch, scope).await?);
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

// formal: no decision — Project the existing capture format onto the writer's typed source format.
pub(super) fn source_format(format: CapturedFormat) -> SourceFormat {
    match format {
        CapturedFormat::Legacy => SourceFormat::Legacy,
        CapturedFormat::Segmented => SourceFormat::Segmented,
    }
}

/// Dispatch hint only. The selected transaction still validates every envelope;
/// concurrent adoption makes the legacy path refuse, never read a v2 lifetime.
pub(in crate::store) async fn sandbox_uses_segments(
    store: &MongoSandboxStore,
    id: &layer2_core::SandboxId,
) -> Result<bool, TransactionLogError> {
    store
        .agents
        .find_one(doc! {
            "sandbox_id": id.as_str(),
            "$or": [
                {"agent_log_format": {"$exists": true}},
                {"document_schema_version": {"$ne": 1_i64}},
            ],
        })
        .await
        .map(|row| row.is_some())
        .map_err(TransactionLogError::Driver)
}

/// The caller already owns a transaction. A segmented capture failure is never
/// converted to None: only a positively identified legacy envelope selects the
/// unchanged legacy validator. The same session binds envelope and aggregate.
pub(in crate::store) async fn capture_segmented(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<CapturedLog>, TransactionLogError> {
    let row = current_row(store, agent, session).await?;
    if read_format(&row)?.is_none() {
        return Ok(None);
    }
    // A raw session cannot establish a transaction stamp, even if its caller
    // already started a transaction. Only the scoped entry can capture v2.
    Err(SandboxStoreError::Unavailable(
        "segmented recovery consumer requires an exclusive transaction scope".into(),
    )
    .into())
}

pub(in crate::store) async fn capture_segmented_scoped(
    store: &MongoSandboxStore,
    agent: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<CapturedLog>, TransactionLogError> {
    let row = current_row_scoped(store, agent, scope).await?;
    if read_format(&row)?.is_none() {
        return Ok(None);
    }
    capture::capture_transaction(store.logs(), agent, scope)
        .await
        .map(Some)
}

async fn current_row(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Document, TransactionLogError> {
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    validate_row(agent, row)
}

async fn current_row_scoped(
    store: &MongoSandboxStore,
    agent: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Document, TransactionLogError> {
    let row = scope
        .find_one(&store.agents, doc! {"_id": agent.id.as_str()})
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    validate_row(agent, row)
}

fn validate_row(agent: &Agent, row: Document) -> Result<Document, TransactionLogError> {
    if read_agent(&row)? != *agent {
        return Err(SandboxStoreError::Conflict.into());
    }
    read_format(&row)?;
    Ok(row)
}

/// Exact envelope fences support both formats; a blanket schema-v1 predicate
/// would refuse every segmented Agent after a successful capture.
pub(in crate::store) async fn fence_filter(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Document, TransactionLogError> {
    let row = current_row(store, agent, session).await?;
    Ok(envelope_filter(agent, &row)?)
}

pub(in crate::store) async fn fence_filter_scoped(
    store: &MongoSandboxStore,
    agent: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Document, TransactionLogError> {
    let row = current_row_scoped(store, agent, scope).await?;
    Ok(envelope_filter(agent, &row)?)
}

pub(in crate::store) fn envelope_filter(
    agent: &Agent,
    row: &Document,
) -> Result<Document, SandboxStoreError> {
    if read_agent(row)? != *agent {
        return Err(SandboxStoreError::Conflict);
    }
    let number = |value, name| signed(value, name).map_err(SandboxStoreError::Corrupt);
    Ok(recovery_agent_fence_filter(
        agent.id.as_str(),
        agent.owner.as_str(),
        agent.sandbox_id.as_str(),
        number(agent.revision, "recovery Agent revision")?,
        number(agent.conversation.last_seq, "recovery Agent head")?,
        row,
    ))
}

pub(in crate::store) async fn fence_agent(
    store: &MongoSandboxStore,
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
