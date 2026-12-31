//! Bounded semantic state and indexed source references shared by all writers.
use super::{
    corrupt,
    evidence::{read_evidence, EvidenceRecord},
    preview_budget::PreviewBudget,
    read_observation::ReadPort,
    writer_projection::Projection,
    Head, TransactionLogError,
};
use crate::stale_turns::proof_budget::find_with_proof_budget;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Collection,
};

// formal: open — Read and validate the exact projection at the caller’s snapshot.
pub async fn read_budgeted<P: ReadPort>(
    projections: &Collection<Document>,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    let row = if let Some(budget) = budget {
        budget
            .document(projections, doc! {"_id":&head.agent_id}, None, session)
            .await?
            .ok_or_else(corrupt)?
    } else {
        // The head has already established this session's snapshot. Override the
        // collection's majority default, which cannot carry atClusterTime. A
        // transaction session has no snapshot_time and keeps its transaction concern.
        let snapshot = session.snapshot_time().is_some();
        let query =
            find_with_proof_budget(projections, doc! {"_id":&head.agent_id}, session, snapshot);
        P::measure_segmented_point(query)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?
    };
    validate_projection::<P>(row, agent, head)
}

// formal: open — Check all mirrored identity fields and record sequence before returning semantic state.
pub fn validate_projection<P: ReadPort>(
    row: Document,
    agent: &Agent,
    head: &Head,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    let projection: Projection = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
    if projection.agent_id == head.agent_id && projection.incarnation == head.incarnation {
        P::evidence_lag("projection", projection.through_seq, head.last_seq);
    }
    if projection.format_version != 1
        || projection.agent_id != head.agent_id
        || projection.incarnation != head.incarnation
        || projection.evidence_generation != head.evidence_generation
        || projection.through_seq != head.last_seq
        || projection.head_revision != head.revision
        || u64::try_from(head.last_seq).ok() != Some(projection.record.through_seq)
    {
        return Err(corrupt().into());
    }
    projection
        .record
        .validate_aggregate(agent)
        .map_err(SandboxStoreError::Corrupt)?;
    Ok(projection.record)
}

// formal: open — Preserve the exact evidence identity, budget and snapshot concern.
pub async fn evidence_budgeted<P: ReadPort>(
    evidence: &Collection<Document>,
    head: &Head,
    kind: &str,
    key: &str,
    session: &mut ClientSession,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<Option<EvidenceRecord>, TransactionLogError> {
    let row = if let Some(budget) = budget {
        budget.document(evidence, doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"evidence_generation":&head.evidence_generation,"kind":kind,"entity_key":key}, None, session).await?
    } else {
        let snapshot = session.snapshot_time().is_some();
        let query = find_with_proof_budget(
            evidence,
            doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,
            "evidence_generation":&head.evidence_generation,"kind":kind,"entity_key":key},
            session,
            snapshot,
        );
        P::measure_segmented_point(query)
            .await
            .map_err(TransactionLogError::Driver)?
    };
    let Some(row) = row else {
        return Ok(None);
    };
    read_evidence(head, kind, key, row)
        .map(Some)
        .map_err(Into::into)
}
