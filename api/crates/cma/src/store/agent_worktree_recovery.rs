//! Lend the readers, the live count and the Agent log writer to the Worktree recovery in Core Store.

use super::agent_log_integrity::{AppendCapacity, TransactionLogError};
use super::agent_log_segments::{
    transaction_scope::{StoreScope, TransactionScope},
    writer_commit::{self, AggregateUpdate, PublicationInput},
};
use super::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};
use cma_core_store::agent_control_transaction::same_agent_incarnation;
use cma_core_store::agent_worktree_recovery::{
    self, RecoveredPublication, RecoveryReaders, RecoveryRequest, RecoveryWriter,
};
use cma_core_store::guarded::lifecycle_admission_filter;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{store::AgentControlStoreError, Agent};

// formal: no decision — Bind the store and its MongoDB client to the recovery in Core Store.
pub(super) async fn begin(
    store: &MongoSandboxStore,
    request: RecoveryRequest<'_>,
) -> Result<Agent, AgentControlStoreError> {
    let credit = store
        .credit_preflight_for_agent(request.agent, request.caller)
        .await
        .ok()
        .flatten();
    let readers = RecoveryReaders {
        agent: super::agents::read_agent,
        sandbox: super::sandboxes::read_sandbox,
        same_agent: same_agent_incarnation,
    };
    let writer = RecoveryWriter {
        store,
        credit: credit.as_ref(),
        check_parent_credit: |store, session, parent, preflight| {
            Box::pin(async move {
                store.check_parent_credit(session, parent, preflight).await??;
                Ok(())
            })
        },
        live_agents: |store, scope, sandbox, workspace| {
            Box::pin(scope.live_agents(store, sandbox, workspace))
        },
        failed_agent_filter: |id, fence, predicate| {
            lifecycle_admission_filter(id, fence, "failed", predicate)
                .map_err(|error| error.to_string())
        },
        publish,
    };
    agent_worktree_recovery::begin(
        &store.client,
        store.core(),
        request,
        readers,
        writer,
        settle,
    )
    .await
}

// formal: no decision — Give the recovered Agent to the writer of the segmented Agent log.
fn publish<'a>(
    store: &'a MongoSandboxStore,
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
        let recorded = writer_commit::publish_existing(store.logs(), scope, input, aggregate).await;
        recorded.map(|_| ())
    })
}

// formal: no decision — Finish the proof of an uncertain commit even when the caller goes away.
fn settle(
    proof: BoxFuture<'static, Result<Agent, AgentControlStoreError>>,
) -> BoxFuture<'static, Result<Result<Agent, AgentControlStoreError>, String>> {
    Box::pin(wait_for_reconciliation("agent worktree recovery", proof))
}
