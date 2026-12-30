//! Bounded semantic state and indexed source references shared by all writers.
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession,
};
use serde::{Deserialize, Serialize};

pub(super) use cma_core_store::agent_log_segments::evidence::{identity, Evidence};
pub(in crate::store) use cma_core_store::agent_log_segments::evidence::{
    plan, read_evidence, EvidenceRecord,
};

#[path = "projection_output.rs"]
pub(super) mod output;

use super::{collections::collection, corrupt, Head, EVIDENCE, PROJECTIONS};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    sandbox_mongo::MongoSandboxStore,
    task_audit::{measure_evidence_read, EvidenceRead},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::store) struct Projection {
    #[serde(rename = "_id")]
    pub agent_id: String,
    pub format_version: i64,
    pub incarnation: String,
    pub evidence_generation: String,
    pub through_seq: i64,
    pub head_revision: i64,
    pub record: AgentLogProjectionState,
}

pub(in crate::store) async fn read(
    store: &MongoSandboxStore,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    read_budgeted(store, agent, head, session, None).await
}

pub(in crate::store) async fn read_budgeted(
    store: &MongoSandboxStore,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
    budget: Option<&mut super::capture::preview_budget::PreviewBudget>,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    let projections = collection(store, PROJECTIONS);
    let row = if let Some(budget) = budget {
        budget
            .document(&projections, doc! {"_id":&head.agent_id}, None, session)
            .await?
            .ok_or_else(corrupt)?
    } else {
        // The head has already established this session's snapshot. Override the
        // collection's majority default, which cannot carry atClusterTime. A
        // transaction session has no snapshot_time and keeps its transaction concern.
        let snapshot = session.snapshot_time().is_some();
        let query = crate::store::stale_turns::find_with_proof_budget(
            &projections,
            doc! {"_id":&head.agent_id},
            session,
            snapshot,
        );
        measure_evidence_read(EvidenceRead::SegmentedPoint, query)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?
    };
    validate_projection(row, agent, head)
}

pub(super) fn validate_projection(
    row: Document,
    agent: &Agent,
    head: &Head,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    let projection: Projection = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
    if projection.agent_id == head.agent_id && projection.incarnation == head.incarnation {
        super::telemetry::lag("projection", projection.through_seq, head.last_seq);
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

pub(in crate::store) async fn evidence(
    store: &MongoSandboxStore,
    head: &Head,
    kind: &str,
    key: &str,
    session: &mut ClientSession,
) -> Result<Option<EvidenceRecord>, TransactionLogError> {
    evidence_budgeted(store, head, kind, key, session, None).await
}

pub(in crate::store) async fn evidence_budgeted(
    store: &MongoSandboxStore,
    head: &Head,
    kind: &str,
    key: &str,
    session: &mut ClientSession,
    budget: Option<&mut super::capture::preview_budget::PreviewBudget>,
) -> Result<Option<EvidenceRecord>, TransactionLogError> {
    let evidence = collection(store, EVIDENCE);
    let row = if let Some(budget) = budget {
        budget.document(&evidence, doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"evidence_generation":&head.evidence_generation,"kind":kind,"entity_key":key}, None, session).await?
    } else {
        let snapshot = session.snapshot_time().is_some();
        let query = crate::store::stale_turns::find_with_proof_budget(
            &evidence,
            doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,
            "evidence_generation":&head.evidence_generation,"kind":kind,"entity_key":key},
            session,
            snapshot,
        );
        measure_evidence_read(EvidenceRead::SegmentedPoint, query)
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
