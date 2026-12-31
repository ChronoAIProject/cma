use super::super::{corrupt, reads, source_keys::CmaReadPort};
use super::*;
use cma_core_store::agent_log_segments::capture_points::{self, CapturedPointSource};
use cma_core_store::agent_log_storage::agent_log_document;
use layer2_core::dependency_diagnostics::response_integrity::Branch;

pub(super) async fn read(
    store: &MongoSandboxStore,
    captured: &CapturedLog,
    sequences: &[u64],
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    read_budgeted(store, captured, sequences, session, snapshot, None).await
}

pub(super) async fn read_budgeted(
    store: &MongoSandboxStore,
    captured: &CapturedLog,
    sequences: &[u64],
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut preview_budget::PreviewBudget>,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    // A transaction can see its own writes. Reject an aggregate/head changed
    // since capture even while the exclusive transaction stamp still matches.
    let row = if let Some(budget) = budget.as_deref_mut() {
        budget
            .document(
                &store.agents,
                doc! {"_id":captured.agent.id.as_str()},
                None,
                session,
            )
            .await?
            .ok_or_else(corrupt)?
    } else {
        agent_log_document(&store.agents, captured.agent.id.as_str(), snapshot)
            .session(&mut *session)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?
    };
    if crate::store::agents::read_agent(&row)? != captured.agent {
        Branch::Snapshot.record();
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    match captured.format {
        CapturedFormat::Legacy => {
            if super::super::read_format(&row)?.is_some() {
                return Err(corrupt().into());
            }
            crate::store::agent_log_integrity::read::legacy_proof_for_context(
                store,
                &captured.agent,
                &row,
                session,
                snapshot,
            )
            .await?;
        }
        CapturedFormat::Segmented => {
            let head = if let Some(budget) = budget.as_deref_mut() {
                reads::preview_head(store, &row, session, budget).await?
            } else {
                super::super::read_head(store, &row, session, snapshot).await?
            };
            if head != captured.active_head {
                Branch::Snapshot.record();
                return Err(SandboxStoreError::SequenceConflict.into());
            }
        }
    }
    let database = store.client.database(&store.agent_log.namespace().db);
    capture_points::read::<CmaReadPort>(
        &database,
        &store.agent_log,
        CapturedPointSource {
            agent_id: &captured.agent.id,
            incarnation: &captured.incarnation,
            head: &captured.active_head,
            active_leaf_digests: &captured.active_leaf_digests,
        },
        sequences,
        session,
        snapshot,
        budget,
    )
    .await
}
