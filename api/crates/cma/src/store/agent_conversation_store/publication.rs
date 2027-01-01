//! Read back a conversation publication and a repeated checkpoint.
use super::*;
pub(in crate::store) use cma_core_store::agent_log_segments::conversation::ReplayAuthority;
pub(super) use cma_core_store::checkpoint_replay_authority::readback::CheckpointReadBack;
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::AgentUpdateOutcome;
use mongodb::bson::Timestamp;

use crate::store::agent_commands::binding::domain_error;

#[cfg(test)]
pub(super) async fn apply_mutation(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    session: &mut mongodb::ClientSession,
) -> Result<ConversationReceipt, ApplyError> {
    let current_row = crate::store::stale_turns::find_with_proof_budget(
        &store.agents,
        doc! { "_id": mutation.agent.id.as_str() },
        session,
        false,
    )
    .await
    .map_err(ApplyError::Driver)?
    .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_agent(&current_row).map_err(ApplyError::Domain)?;
    scoped::publish_unsegmented(caller, store, (current, current_row), mutation, session).await
}

pub(super) fn reconcile_unknown_commit_boxed(
    store: MongoSandboxStore,
    receipt: ConversationReceipt,
    writer: &'static str,
    snapshot_time: Timestamp,
    error: mongodb::error::Error,
) -> futures_util::future::BoxFuture<'static, Result<Vec<AgentLogEntry>, SandboxStoreError>> {
    Box::pin(async move {
        let commit_error = error.to_string();
        let unresolved_error = commit_error.clone();
        wait_for_reconciliation("agent conversation commit", async move {
            if reconcile_conversation_after_commit(&store, &receipt, snapshot_time).await? {
                crate::telemetry::work::admission_writer_committed(
                    &receipt.agent,
                    receipt.agent.revision - 1,
                    &receipt.logs,
                    writer,
                    "reconciled",
                );
                publish_work(&store, &receipt.logs, "reconciled");
                Ok(receipt.logs)
            } else {
                Err(SandboxStoreError::Unavailable(format!(
                    "agent conversation commit remained unknown: {unresolved_error}"
                )))
            }
        })
        .await
        .map_err(|deadline| {
            SandboxStoreError::Unavailable(format!("{deadline}; ambiguous commit: {commit_error}"))
        })?
    })
}

pub(super) use super::admission::require_current_replay;

// formal: blocked — Ask for the current writer only after the checkpoint was found. | Awaited MongoDB driver | CoreStore::read_back_checkpoint finds the stored answer. | store::agent_conversation_store::checkpoint_tests::failpoints::checkpoint_reanchor_reconciles_ambiguous_commit_without_replaying_the_old_anchor
pub(super) async fn reconcile_checkpoint(
    store: &MongoSandboxStore,
    asked: &CheckpointReadBack<'_>,
    owner: Option<&OwnershipToken>,
    snapshot_time: Timestamp,
) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
    let outcome = store
        .core()
        .read_back_checkpoint(store.logs(), asked, snapshot_time, domain_error)
        .await?;
    if outcome.is_some() {
        require_current_replay(store, asked.agent, asked.authority(), owner, asked.next).await?;
    }
    Ok(outcome)
}
