//! Lend the readers, the live count and the Agent log writer to the Worktree recovery in Core Store.

use super::agent_control_transaction::same_agent_incarnation;
use super::agent_conversation_store::carry_checkpoint_fields;
use super::agent_log_integrity::{
    carry_integrity_for_revision, AppendCapacity, TransactionLogError,
};
use super::agent_log_segments::{
    transaction_scope::{StoreScope, TransactionScope},
    writer_commit::{self, AggregateUpdate, PublicationInput},
};
use super::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use cma_core_store::agent_worktree_recovery::{
    self, RecoveredPublication, RecoveryRequest, WorktreeRecoveryPort,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{AgentControlStoreError, SandboxStoreError},
    Agent, Sandbox,
};
use layer2_core::{SandboxId, WorkspaceId};
use mongodb::bson::Document;

// formal: no decision — Bind the store and its MongoDB client to the recovery in Core Store.
pub(super) async fn begin(
    store: &MongoSandboxStore,
    request: RecoveryRequest<'_>,
) -> Result<Agent, AgentControlStoreError> {
    agent_worktree_recovery::begin(&store.client, store.core(), store, request).await
}

impl WorktreeRecoveryPort for MongoSandboxStore {
    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(document)
    }

    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::sandboxes::read_sandbox(document)
    }

    fn same_agent(current: &Agent, expected: &Agent) -> bool {
        same_agent_incarnation(current, expected)
    }

    fn live_agents<'a>(
        &'a self,
        scope: &'a mut TransactionScope<'_>,
        sandbox: &'a SandboxId,
        workspace: &'a WorkspaceId,
    ) -> BoxFuture<'a, Result<u64, TransactionLogError>> {
        Box::pin(scope.live_agents(self, sandbox, workspace))
    }

    fn failed_agent_filter(
        id: &str,
        fence: Option<u64>,
        predicate: Document,
    ) -> Result<Document, String> {
        lifecycle_admission_filter(id, fence, "failed", predicate)
            .map_err(|error| error.to_string())
    }

    fn carry_checkpoint(
        row: &Document,
        current: &Agent,
        next: &Agent,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError> {
        carry_checkpoint_fields(row, current, next, fields)
    }

    fn carry_integrity(
        row: &Document,
        current: &Agent,
        next: &Agent,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError> {
        carry_integrity_for_revision(row, current, next, fields)
    }

    fn publish<'a>(
        &'a self,
        scope: &'a mut TransactionScope<'_>,
        publication: RecoveredPublication<'a>,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async move {
            let input = PublicationInput {
                operation: &publication.operation,
                current: publication.current,
                next: publication.next,
                logs: &[],
                capacity: AppendCapacity::Normal,
                result_digest: publication.result_digest,
            };
            let aggregate = AggregateUpdate {
                filter: publication.filter,
                fields: publication.fields,
            };
            let recorded = writer_commit::publish_existing(self, scope, input, aggregate).await;
            recorded.map(|_| ())
        })
    }

    fn settle(
        proof: BoxFuture<'static, Result<Agent, AgentControlStoreError>>,
    ) -> BoxFuture<'static, Result<Result<Agent, AgentControlStoreError>, String>> {
        Box::pin(wait_for_reconciliation("agent worktree recovery", proof))
    }
}
