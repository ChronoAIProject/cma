//! Assemble a publication only after the caller's capture context is certified.
use super::{
    rules::{
        admits_rollover, asks_rollover, has_stored_source, is_turn_row, publication_continues,
        publication_route, publication_source, queued_source_open, recovery_refusal,
        stored_exactly, turn_evidence_current, turn_source, AgentPosition, CapturedBasis, Lineage,
        PublicationRoute, QueuedSource, RecoveryChange, StoredTurn, TurnSource,
    },
    *,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::{
    agent_log_segments::{
        capture::points_transaction,
        corrupt, digest,
        evidence::{self, EvidenceRecord},
        log_store::agent_database,
        projection::stored,
        publication, source_keys,
        writer_admission::{self, AdmissionKind},
        writer_plan::{self, ensure_append_batch_size, needs_normal_rollover},
        writer_projection,
        writer_reconcile::rules::receipt_lookup,
    },
    stale_turns::proof_budget::find_with_proof_budget,
};
use layer2_core::sandbox::{
    AgentLogProjectionState, AgentLogTurnFacts, AgentStatus, ConversationState,
};
use mongodb::{
    bson::{self, doc},
    ClientSession, Collection,
};
use std::collections::BTreeSet;

pub(super) struct EvidenceWrite {
    pub before: Option<Document>,
    pub after: Document,
}

// formal: no decision — Project what an Agent keeps for its whole life.
fn lineage<'a>(agent: &'a Agent, incarnation: &'a str) -> Lineage<'a> {
    Lineage {
        id: agent.id.as_str(),
        incarnation,
        fingerprint: &agent.creation_fingerprint,
        worktree: agent.creation_worktree_id().as_str(),
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        workspace: agent.workspace_id.as_str(),
    }
}

// formal: no decision — Project the stored position of an Agent.
fn position(agent: &Agent) -> AgentPosition {
    AgentPosition {
        revision: agent.revision,
        last: agent.conversation.last_seq,
    }
}

// formal: core — Continue only the captured Agent by exactly the supplied entries. | Agent and digest | Compare the whole captured Agent and every entry time before the first read. | agent_log_segments::writer_commit::rules::publication_continues
fn require_basis<I>(
    captured: &CapturedLog<I>,
    input: &PublicationInput<'_>,
) -> Result<(), SandboxStoreError> {
    let (current, next) = (input.current, input.next);
    let (before, after) = (digest::incarnation(current), digest::incarnation(next));
    let projected = captured.projection();
    let times: Vec<&str> = input
        .logs
        .iter()
        .map(|entry| entry.appended_at.as_str())
        .collect();
    if !publication_continues(
        (current, captured.agent()),
        <Agent as PartialEq>::eq,
        &lineage(current, &before),
        &lineage(next, &after),
        (position(current), position(next)),
        &CapturedBasis {
            incarnation: captured.incarnation(),
            projected: (
                projected.max_opened_generation,
                projected.max_retired_generation,
            ),
            generations: (
                captured.max_opened_generation(),
                captured.max_retired_generation(),
            ),
        },
        &times,
        &input.operation.appended_at,
    ) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: core — Use only the admission that is stored for this exact operation. | BSON and MongoDB driver | Read it on the caller's transaction and compare its whole encoding with the supplied one. | agent_log_segments::writer_commit::rules::stored_exactly
pub(in crate::agent_log_segments) async fn stored_admission<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    operation: &PublicationIdentity,
    supplied: &Admission,
    session: &mut ClientSession,
) -> Result<Admission, TransactionLogError> {
    let database = agent_database(store);
    let stored = writer_admission::read(&database, current, operation, session)
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    if !stored_exactly(
        Some(&bson::serialize_to_document(&stored).map_err(|_| corrupt())?),
        &bson::serialize_to_document(supplied).map_err(|_| corrupt())?,
        <Document as PartialEq>::eq,
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(stored)
}

// formal: core — Give a publication only the permission of its stored admission. | BSON, digest and MongoDB driver | Refuse a recorded operation first, then certify the head, the queued sources, the plan and its evidence in the original order. | agent_log_segments::writer_commit::rules::publication_route
pub(super) async fn assemble<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    captured: &CapturedLog<TransactionIdentity>,
    input: PublicationInput<'_>,
    bootstrap: Option<&BootstrapPlan>,
    admission: Option<&Admission>,
) -> Result<PreparedPublication<TransactionIdentity>, TransactionLogError> {
    captured.validate_transaction(store, scope)?;
    let transaction = scope.identity();
    input.operation.validate()?;
    ensure_append_batch_size(input.logs.len())?;
    require_basis(captured, &input)?;
    let (current, next) = (input.current, input.next);
    let id = publication::identity(
        current.id.as_str(),
        captured.incarnation(),
        &input.operation.key,
    );
    let lookup = receipt_lookup(&id, false);
    if let Some(row) = find_with_proof_budget(
        &store.segments.publications,
        doc! { (lookup.id_field): lookup.id },
        scope.session(),
        lookup.snapshot,
    )
    .await
    .map_err(TransactionLogError::Driver)?
    {
        Publication::read(row)?.matches_request(current, input.operation)?;
        return Err(SandboxStoreError::Unavailable(
            "Agent log publication is already recorded; reconcile the original result".into(),
        )
        .into());
    }
    let source = publication_source(captured.format());
    let stored = if let Some(supplied) = admission {
        let stored =
            stored_admission(store, current, input.operation, supplied, scope.session()).await?;
        stored.permits(current, input.operation, stored.kind)?;
        Some(stored)
    } else {
        None
    };
    let change = RecoveryChange {
        entries: input.logs.len(),
        conversation: (&current.conversation, &next.conversation),
        worktree: (current.worktree_id.as_str(), next.worktree_id.as_str()),
        status: (next.status.name(), AgentStatus::Ready.name()),
    };
    let route = publication_route(
        source,
        bootstrap,
        stored.as_ref().map(|admission| admission.kind),
        &change,
        <ConversationState as PartialEq>::eq,
    );
    let (before, permit, permission) = match route {
        PublicationRoute::Adopt(permission) => {
            let admitted = stored.as_ref().ok_or_else(closed)?;
            let (head, permit) = bootstrap.ok_or_else(closed)?.publication_parts(
                captured,
                input.operation,
                admitted,
            )?;
            // The first segmented head must satisfy the same source-key
            // checks as its readers, even if the catalog changed after admission.
            source_keys::prove::<P>(
                &agent_database(store),
                None,
                &head,
                scope.session(),
                false,
                None,
                None,
            )
            .await?;
            (head, Some(permit), permission)
        }
        PublicationRoute::Continue(permission) => {
            (captured.active_head().clone(), None, permission)
        }
        PublicationRoute::Closed => return Err(closed().into()),
        PublicationRoute::Conflict => return Err(SandboxStoreError::Conflict.into()),
        PublicationRoute::RecoveryChanged => return Err(recovery_changed(source).into()),
    };
    certify_queued_sources(store, scope, captured, &before, input.logs).await?;
    let batch = EncodedBatch::for_turn(&before, input.logs, current.conversation.active_turn)?;
    let plan = writer_plan::plan(
        &before,
        captured.active_leaf_digests().clone(),
        &batch,
        input.capacity,
        permission,
        source,
        &input.operation.key,
    )?;
    let mut delta = writer_projection::plan(
        current,
        next,
        &before,
        &plan.head,
        captured.projection(),
        input.logs,
        source,
    )?;
    let receipt = Publication::new(
        current,
        next,
        &plan.head,
        input.operation,
        input.result_digest,
    )?;
    let mut evidence = certify_evidence(
        &store.segments.evidence,
        scope.session(),
        &before,
        captured,
        std::mem::take(&mut delta.evidence),
    )
    .await?;
    evidence.extend(output::plan(store, scope, captured, &before, &plan.head, input.logs).await?);
    let active_proof = if store.active_log_proofs {
        Some(ActiveProof::successor(
            &before,
            current.revision,
            next.revision,
            &plan,
            captured.active_leaf_digests(),
            batch.rows(),
        )?)
    } else {
        None
    };
    Ok(PreparedPublication {
        transaction,
        database: store.agents.namespace().db,
        current: current.clone(),
        next: next.clone(),
        source,
        before,
        batch,
        plan,
        active_proof,
        delta,
        evidence,
        receipt,
        admission: stored,
        permit,
    })
}

/// Rollover admission is serialized with the gate and consumed in the publication's
/// transaction. Existing-segment appends require no new activation admission.
// formal: core — Admit a rollover only for a normal publication that needs one. | MongoDB driver | Plan the batch only for a publication that may roll over, and use the gate on the caller's transaction. Where the first rule asks for no read, the function forwards that no and the last rule still decides from every part. Also decided by agent_log_segments::writer_commit::rules::asks_rollover. | agent_log_segments::writer_commit::rules::admits_rollover
pub(super) async fn admit_rollover<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    captured: &CapturedLog<TransactionIdentity>,
    input: &PublicationInput<'_>,
    adoption: Option<&(&BootstrapPlan, &Admission)>,
) -> Result<Option<Admission>, TransactionLogError> {
    let needed = if asks_rollover(adoption, input.capacity) {
        needs_normal_rollover(
            captured.active_head(),
            input.logs,
            input.current.conversation.active_turn,
        )?
    } else {
        false
    };
    if !admits_rollover(adoption, input.capacity, needed) {
        return Ok(None);
    }
    writer_admission::admit_publication(
        &agent_database(store),
        input.current,
        input.operation,
        AdmissionKind::Rollover,
        &layer2_core::now_rfc3339(),
        scope.session(),
    )
    .await
    .map(Some)
}

// formal: core — Consume a queued message only while its stored evidence is open. | Agent log fold and MongoDB driver | Read each captured source once, in order, before its evidence row. | agent_log_segments::writer_commit::rules::queued_source_open
async fn certify_queued_sources<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    captured: &CapturedLog<TransactionIdentity>,
    head: &Head,
    logs: &[AgentLogEntry],
) -> Result<(), TransactionLogError> {
    let sources = logs
        .iter()
        .filter_map(AgentLogProjectionState::queued_owner)
        .filter(|sequence| has_stored_source(*sequence, captured.through()))
        .collect::<BTreeSet<_>>();
    for sequence in sources {
        let entries = points_transaction(store, captured, &[sequence], scope).await?;
        let entry = entries.first().ok_or_else(corrupt)?;
        captured
            .projection()
            .validate_queued_source(entry)
            .map_err(SandboxStoreError::Corrupt)?;
        let stored = stored::evidence(
            store,
            head,
            "queued",
            &sequence.to_string(),
            scope.session(),
        )
        .await?;
        let stored = match stored {
            Some(EvidenceRecord::Queued {
                sequence,
                consumed_by,
            }) => Some(QueuedSource {
                sequence,
                consumed: consumed_by,
            }),
            _ => None,
        };
        if !queued_source_open(sequence, stored) {
            return Err(corrupt().into());
        }
    }
    Ok(())
}

// formal: core — Check the captured facts of the turn rows only. | BSON and MongoDB driver | Read every row under the caller's budget and bind it to its original before image. | agent_log_segments::writer_commit::rules::is_turn_row
async fn certify_evidence<I>(
    evidence: &Collection<Document>,
    session: &mut ClientSession,
    head: &Head,
    captured: &CapturedLog<I>,
    changes: Vec<Document>,
) -> Result<Vec<EvidenceWrite>, TransactionLogError> {
    let mut writes = Vec::with_capacity(changes.len());
    for after in changes {
        let id = after.get_str("_id").map_err(|_| corrupt())?;
        let kind = after.get_str("kind").map_err(|_| corrupt())?;
        let key = after.get_str("entity_key").map_err(|_| corrupt())?;
        let before = find_with_proof_budget(evidence, doc! {"_id":id}, &mut *session, false)
            .await
            .map_err(TransactionLogError::Driver)?;
        let record = before
            .as_ref()
            .map(|row| evidence::read_evidence(head, kind, key, row.clone()))
            .transpose()?;
        if is_turn_row(kind) {
            certify_turn(captured.projection(), key, record.as_ref(), head.last_seq)?;
        }
        writes.push(EvidenceWrite { before, after });
    }
    Ok(writes)
}

// formal: core — Accept a turn row only with its captured facts, or as a new turn. | Agent log projection | Read the sequence of the row, then its stored kind. | agent_log_segments::writer_commit::rules::turn_evidence_current
#[doc(hidden)]
pub fn certify_turn(
    state: &AgentLogProjectionState,
    key: &str,
    record: Option<&EvidenceRecord>,
    last: i64,
) -> Result<(), SandboxStoreError> {
    let sequence = key.parse::<u64>().map_err(|_| corrupt())?;
    let stored = match record {
        None => StoredTurn::Absent,
        Some(EvidenceRecord::Turn { facts }) => StoredTurn::Turn(facts.as_ref()),
        Some(_) => StoredTurn::Other,
    };
    if !turn_evidence_current(
        captured_turn(state, sequence),
        stored,
        sequence,
        last,
        <AgentLogTurnFacts as PartialEq>::eq,
    ) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: core — Select the captured facts of one turn, the active turn first. | Agent log projection | Read the sequences of both captured turns. | agent_log_segments::writer_commit::rules::turn_source
pub fn captured_turn(state: &AgentLogProjectionState, sequence: u64) -> Option<&AgentLogTurnFacts> {
    let (active, completed) = (state.active.as_ref(), state.latest_completed.as_ref());
    match turn_source(
        sequence,
        active.map(|facts| facts.turn_sequence),
        completed.map(|facts| facts.turn_sequence),
    )? {
        TurnSource::Active => active,
        TurnSource::Completed => completed,
    }
}

// formal: core — Construct the original refusal for the captured format. | Domain error | Keep the original error type. | agent_log_segments::writer_commit::rules::recovery_refusal
fn recovery_changed(source: SourceFormat) -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction(recovery_refusal(source))
}

// formal: no decision — Construct the original closed-adoption error.
fn closed() -> SandboxStoreError {
    SandboxStoreError::Unavailable(
        "Agent log adoption requires its original admission and complete staged proof".into(),
    )
}
