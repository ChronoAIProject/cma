//! Bounded semantic state and indexed source references shared by all writers.
use layer2_core::sandbox::{Agent, AgentLogProjectionState};
use mongodb::{bson::Document, ClientSession};

#[path = "projection_output.rs"]
pub(super) mod output;

use super::{collections::collection, corrupt, Head, EVIDENCE, PROJECTIONS};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    sandbox_mongo::MongoSandboxStore,
    task_audit::{measure_evidence_read, EvidenceRead},
};

pub(in crate::store) use cma_core_store::agent_log_storage::publication_projection::Projection;
use cma_core_store::{
    agent_log_reader_rules::projection_lag_matches,
    agent_log_storage::{
        publication_evidence::evidence_point_filter,
        publication_projection::projection_point_filter,
    },
};

pub(super) use cma_core_store::agent_log_storage::publication_evidence::{identity, Evidence};
pub(in crate::store) use cma_core_store::agent_log_storage::publication_evidence::{
    plan, read_evidence, EvidenceRecord,
};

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
    let filter = projection_point_filter(head);
    let row = if let Some(budget) = budget {
        budget
            .document(&projections, filter, None, session)
            .await?
            .ok_or_else(corrupt)?
    } else {
        // The head has already established this session's snapshot. Override the
        // collection's majority default, which cannot carry atClusterTime. A
        // transaction session has no snapshot_time and keeps its transaction concern.
        let snapshot = session.snapshot_time().is_some();
        let query = crate::store::stale_turns::find_with_proof_budget(
            &projections,
            filter,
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
    let projection = Projection::read(row)?;
    if projection_lag_matches(
        (&projection.agent_id, &projection.incarnation),
        (&head.agent_id, &head.incarnation),
    ) {
        super::telemetry::lag("projection", projection.through_seq, head.last_seq);
    }
    projection
        .into_validated_state(agent, head)
        .map_err(Into::into)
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
    let filter = evidence_point_filter(head, kind, key);
    let row = if let Some(budget) = budget {
        budget.document(&evidence, filter, None, session).await?
    } else {
        let snapshot = session.snapshot_time().is_some();
        let query =
            crate::store::stale_turns::find_with_proof_budget(&evidence, filter, session, snapshot);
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
