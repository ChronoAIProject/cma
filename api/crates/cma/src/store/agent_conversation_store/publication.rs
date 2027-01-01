//! Publish a conversation in the transaction of a test.
use super::*;
use crate::store::agent_commands::binding::domain_error;
pub(super) use cma_core_store::{
    agent_log_segments::conversation::ReplayAuthority,
    conversation_commit::prove_writer as require_current_replay,
};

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

pub(in crate::store) async fn reconcile_conversation(
    store: &MongoSandboxStore,
    receipt: &ConversationReceipt,
) -> Result<bool, SandboxStoreError> {
    store
        .core()
        .receipt_is_stored_at(store.logs(), receipt, None, domain_error)
        .await
}

pub(in crate::store) async fn reconcile_conversation_snapshot(
    store: &MongoSandboxStore,
    receipt: &ConversationReceipt,
    session: &mut mongodb::ClientSession,
) -> Result<bool, SandboxStoreError> {
    store
        .core()
        .receipt_is_stored(store.logs(), receipt, session, domain_error)
        .await
}
