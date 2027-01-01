//! Validated snapshot reads for conversation projections.
use cma_core_store::conversation_pending_approvals as core;

use super::*;
use crate::store::agent_commands::binding::domain_error;

pub(in crate::store) async fn pending_approvals_snapshot(
    store: &MongoSandboxStore,
    id: &AgentId,
    session: &mut mongodb::ClientSession,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    core::pending_approvals(store.logs(), id, store.bounded_approval_reads, session).await
}

impl MongoSandboxStore {
    pub(crate) fn with_bounded_approval_reads(mut self, enabled: bool) -> Self {
        self.bounded_approval_reads = enabled;
        self
    }
}

#[cfg(test)]
pub(in crate::store) async fn reconcile_conversation(
    store: &MongoSandboxStore,
    receipt: &ConversationReceipt,
) -> Result<bool, SandboxStoreError> {
    store
        .core()
        .receipt_is_stored_at(store.logs(), receipt, None, domain_error)
        .await
}

pub(super) async fn reconcile_conversation_after_commit(
    store: &MongoSandboxStore,
    receipt: &ConversationReceipt,
    snapshot_time: mongodb::bson::Timestamp,
) -> Result<bool, SandboxStoreError> {
    store
        .core()
        .receipt_is_stored_at(store.logs(), receipt, Some(snapshot_time), domain_error)
        .await
}

#[cfg(test)]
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

pub(super) async fn snapshot_session(
    store: &MongoSandboxStore,
    snapshot_time: Option<mongodb::bson::Timestamp>,
) -> Result<mongodb::ClientSession, SandboxStoreError> {
    core::snapshot_session(&store.client, snapshot_time)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
}
