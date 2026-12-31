//! Bounded semantic state and indexed source references shared by all writers.
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::{bson::Document, ClientSession};

pub(super) use cma_core_store::agent_log_segments::evidence::{identity, Evidence};
pub(in crate::store) use cma_core_store::agent_log_segments::evidence::{
    plan, read_evidence, EvidenceRecord,
};

#[path = "projection_output.rs"]
pub(super) mod output;

use super::{source_keys::CmaReadPort, Head};
use crate::store::{agent_log_integrity::TransactionLogError, sandbox_mongo::MongoSandboxStore};
use cma_core_store::agent_log_segments::projection;

pub(in crate::store) use cma_core_store::agent_log_segments::writer_projection::Projection;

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
    projection::read_budgeted::<CmaReadPort>(
        &store.segment_logs.projections,
        agent,
        head,
        session,
        budget,
    )
    .await
}

pub(super) fn validate_projection(
    row: Document,
    agent: &Agent,
    head: &Head,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    projection::validate_projection::<CmaReadPort>(row, agent, head)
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
    projection::evidence_budgeted::<CmaReadPort>(
        &store.segment_logs.evidence,
        head,
        kind,
        key,
        session,
        budget,
    )
    .await
}
