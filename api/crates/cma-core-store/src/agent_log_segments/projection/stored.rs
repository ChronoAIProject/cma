//! Projection and evidence points read through one application store.
use super::super::{
    evidence::EvidenceRecord, log_store::SegmentLogStore, preview_budget::PreviewBudget, Head,
    TransactionLogError,
};
use layer2_core::sandbox::{Agent, AgentLogProjectionState};
use mongodb::ClientSession;

// formal: core — Read the original projection without a preview budget. | agent_log_segments::projection::identity::plan_projection_read
pub async fn read<S: SegmentLogStore>(
    store: &S,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    read_budgeted(store, agent, head, session, None).await
}

// formal: core — Supply the original projection handle and the caller's budget. | agent_log_segments::projection::identity::plan_projection_read
pub async fn read_budgeted<S: SegmentLogStore>(
    store: &S,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
    budget: Option<&mut PreviewBudget<S::Reads>>,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    super::read_budgeted::<S::Reads>(&store.segments().projections, agent, head, session, budget)
        .await
}

// formal: core — Read the original evidence point without a preview budget. | agent_log_segments::evidence::header::record_allowed
pub async fn evidence<S: SegmentLogStore>(
    store: &S,
    head: &Head,
    kind: &str,
    key: &str,
    session: &mut ClientSession,
) -> Result<Option<EvidenceRecord>, TransactionLogError> {
    evidence_budgeted(store, head, kind, key, session, None).await
}

// formal: core — Supply the original evidence handle and the caller's budget. | agent_log_segments::evidence::header::record_allowed
pub async fn evidence_budgeted<S: SegmentLogStore>(
    store: &S,
    head: &Head,
    kind: &str,
    key: &str,
    session: &mut ClientSession,
    budget: Option<&mut PreviewBudget<S::Reads>>,
) -> Result<Option<EvidenceRecord>, TransactionLogError> {
    super::evidence_budgeted::<S::Reads>(
        &store.segments().evidence,
        head,
        kind,
        key,
        session,
        budget,
    )
    .await
}
