//! Settle a proven, never-dispatched Agent bootstrap and its exclusive allocation together.

use super::rules::{
    agent_failed_before_dispatch, bootstrap_children, bootstrap_is_exclusive,
    bootstrap_parent_is_idle, bootstrap_workspace_is_own, failure_is_published,
    worktree_is_removed, BootstrapParent, FailedAgent, FailedBootstrap, FailedMessage,
};
use super::{
    agent_operation, child_worktree, find, has_sibling, is_new_seal, message_state,
    sandbox_operation, RepositoryFailureCalls, TaskOperation,
};
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::sandbox_transactions::retirement_seal::RetireRequest;
use crate::sandbox_transactions::{conflict, ApplyError};
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::GuardedTerminal;
use crate::workspaces::read_workspace;
use crate::worktrees::read_worktree;
use crate::CoreStore;
use cma_kit_mongo::guarded::TransitionOutcome;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{Agent, AgentLogEntry, Sandbox};
use layer2_core::{SandboxId, StoreError, SubjectId};
use mongodb::bson::{doc, DateTime, Document};
use mongodb::ClientSession;
use serde::de::DeserializeOwned;

/// The claim under which a failed creation is settled.
#[derive(Clone, Copy)]
pub struct BootstrapLease<'a> {
    pub id: &'a str,
    pub token: &'a str,
    pub owner: &'a SubjectId,
    /// The failure of the creation as its worker saw it.
    pub error: &'a str,
}

/// The failure that is published with the retirement.
#[derive(Clone, Copy)]
pub struct BootstrapFailure<'a> {
    pub lease: BootstrapLease<'a>,
    pub sandbox_id: &'a SandboxId,
    /// What the Agent itself recorded, when its log still says so.
    pub diagnostic: Option<&'a str>,
}

/// The steps of other owners when a failed bootstrap retires its Sandbox.
pub struct BootstrapCalls<S, O> {
    pub failure: RepositoryFailureCalls<S, O>,
    /// The live claim of the operation.
    pub live_claim: fn(BootstrapLease<'_>) -> Document,
    /// What the last log entry of the Agent says about its failure.
    pub diagnostic: fn(&Agent, &AgentLogEntry, i64) -> Option<String>,
    pub publish: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        BootstrapFailure<'a>,
    ) -> BoxFuture<'a, Result<TransitionOutcome, StoreError>>,
    pub notify: fn(&S, &SandboxId),
}

// formal: no decision — Keep the error text of an unavailable bootstrap retirement.
pub fn bootstrap_unavailable(error: impl std::fmt::Debug) -> StoreError {
    StoreError::Unavailable(format!("bootstrap retirement: {error:?}"))
}

// formal: no decision — Construct the existing conflict of a lost claim.
fn superseded() -> StoreError {
    StoreError::RevisionConflict {
        expected: 0,
        actual: 1,
    }
}

impl CoreStore {
    /// Retire the Sandbox of a failed first Agent and fail its operation. False
    /// means that something else may still use the Sandbox.
    // formal: blocked — Start, stage and commit one transaction, and abort it when nothing was staged. | MongoDB driver | No choice here. | repository_failure::an_unreachable_retirement_says_so
    pub async fn retire_failed_bootstrap<S: Sync, O>(
        &self,
        store: &S,
        lease: BootstrapLease<'_>,
        calls: &BootstrapCalls<S, O>,
    ) -> Result<bool, StoreError>
    where
        O: DeserializeOwned + Send + Sync,
    {
        let client = self.database().client();
        let mut tx = client
            .start_session()
            .await
            .map_err(bootstrap_unavailable)?;
        let scope = TransactionScope::start(&mut tx)
            .await
            .map_err(bootstrap_unavailable)?;
        let staged = Box::pin(self.stage_failed_bootstrap(store, scope, lease, calls)).await;
        let sandbox_id = match staged {
            Ok(Some(sandbox_id)) => sandbox_id,
            Ok(None) => {
                tx.abort_guarded().await.map_err(bootstrap_unavailable)?;
                return Ok(false);
            }
            Err(error) => {
                let _ = tx.abort_guarded().await;
                return Err(error);
            }
        };
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => {
                (calls.notify)(store, &sandbox_id);
                Ok(true)
            }
            CommitOutcome::Failed(error)
            | CommitOutcome::Retry(error)
            | CommitOutcome::Unknown(error) => Err(bootstrap_unavailable(error)),
        }
    }

    // formal: blocked — Find the exclusive Sandbox, seal it, then publish the failure of the operation. | MongoDB driver | Decided by sandbox_transactions::repository_failure::rules::seal_is_new and sandbox_transactions::repository_failure::rules::failure_is_published. | repository_failure::an_unreachable_retirement_says_so
    async fn stage_failed_bootstrap<S, O>(
        &self,
        store: &S,
        mut scope: TransactionScope<'_>,
        lease: BootstrapLease<'_>,
        calls: &BootstrapCalls<S, O>,
    ) -> Result<Option<SandboxId>, StoreError>
    where
        O: DeserializeOwned + Send + Sync,
    {
        let Some((sandbox, diagnostic)) = self
            .exclusive_failed_bootstrap(scope.session(), lease, calls)
            .await
            .map_err(bootstrap_unavailable)?
        else {
            return Ok(None);
        };
        let retire_id = format!("bootstrap-retire:{}", lease.id);
        let request = RetireRequest {
            sandbox_id: &sandbox.id,
            owner: lease.owner,
            op_id: &retire_id,
            member: (calls.failure.member)(store).unwrap_or("bootstrap-failure"),
            now_ms: DateTime::now().timestamp_millis(),
        };
        let outcome = (calls.failure.seal)(store, &mut scope, &request)
            .await
            .map_err(bootstrap_unavailable)?;
        if !is_new_seal(&outcome) {
            return Err(superseded());
        }
        let failure = BootstrapFailure {
            lease,
            sandbox_id: &sandbox.id,
            diagnostic: diagnostic.as_deref(),
        };
        let published = (calls.publish)(store, scope.release(), failure).await?;
        if !failure_is_published(published) {
            return Err(superseded());
        }
        Ok(Some(sandbox.id))
    }

    /// The Sandbox that only this failed bootstrap uses, and what the Agent
    /// recorded about its failure.
    // formal: blocked — Read the operation, its Agent, Sandbox, Workspace and Worktree, and every other row that may hold work. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::repository_failure::rules::bootstrap_children, sandbox_transactions::repository_failure::rules::bootstrap_parent_is_idle, sandbox_transactions::repository_failure::rules::bootstrap_workspace_is_own, sandbox_transactions::repository_failure::rules::bootstrap_is_exclusive and sandbox_transactions::repository_failure::rules::worktree_is_removed. Each read depends on the preceding permission. | repository_failure::an_unreachable_retirement_says_so
    async fn exclusive_failed_bootstrap<S, O>(
        &self,
        session: &mut ClientSession,
        lease: BootstrapLease<'_>,
        calls: &BootstrapCalls<S, O>,
    ) -> Result<Option<(Sandbox, Option<String>)>, ApplyError>
    where
        O: DeserializeOwned + Send + Sync,
    {
        let operation = self
            .lifecycle_rows::<O>()
            .find_one((calls.live_claim)(lease))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let operation = (calls.failure.operation)(&operation);
        let Some((sandbox_id, agent_id)) = bootstrap_children(FailedBootstrap {
            owner: lease.owner.as_str(),
            operation_owner: operation.owner,
            names_sandbox: operation.names_sandbox,
            names_workspace: operation.names_workspace,
            sandbox_id: operation.sandbox_id,
            agent_id: operation.agent_id,
        }) else {
            return Ok(None);
        };
        let purged = purged_agent_filter(sandbox_id, agent_id);
        let Some(row) = find(&self.agents(), purged, session).await? else {
            return Ok(None);
        };
        let agent = (calls.failure.read_agent)(&row).map_err(ApplyError::Domain)?;
        if !failed_before_dispatch(&agent, operation) {
            return Ok(None);
        }
        let diagnostic = recorded_entry(&row).and_then(|entry| {
            (calls.diagnostic)(&agent, &entry, DateTime::now().timestamp_millis())
        });
        let parent = doc! {"_id": sandbox_id, "owner": lease.owner.as_str(), "status": "active"};
        let Some(row) = find(&self.sandboxes(), parent, session).await? else {
            return Ok(None);
        };
        let sandbox = (calls.failure.read_sandbox)(&row).map_err(ApplyError::Domain)?;
        if !bootstrap_parent_is_idle(BootstrapParent {
            origin_operation: sandbox_operation(&sandbox),
            operation_id: operation.id,
            has_operation: sandbox.in_flight_operation().is_some(),
            provision_reserved: sandbox.lifecycle.runtime_provision.is_some(),
            workspace_profiles: sandbox.profile.content.workspace_profiles.len(),
        }) {
            return Ok(None);
        }
        let named = doc! {"_id": agent.workspace_id.as_str(), "sandbox_id": sandbox_id};
        let Some(row) = find(&self.workspaces(), named, session).await? else {
            return Ok(None);
        };
        let workspace = read_workspace(&row).map_err(ApplyError::Domain)?;
        let own = bootstrap_workspace_is_own(
            workspace.owner.as_str(),
            sandbox.owner.as_str(),
            workspace.bootstrap_profile_slot(),
            || workspace.origin_matches_sandbox_profile(&sandbox),
        );
        let worktrees = self.worktree_rows();
        let authority = if own {
            Some(self.has_other_authority(&workspace, session).await?)
        } else {
            None
        };
        let sibling = if authority == Some(false) {
            Some(has_sibling(&self.agents(), sandbox_id, agent_id, session).await?)
        } else {
            None
        };
        let other_worktree = if sibling == Some(false) {
            Some(has_sibling(&worktrees, sandbox_id, agent.worktree_id.as_str(), session).await?)
        } else {
            None
        };
        if !bootstrap_is_exclusive(own, authority, sibling, other_worktree) {
            return Ok(None);
        }
        let named = doc! {"_id": agent.worktree_id.as_str()};
        let Some(row) = find(&worktrees, named, session).await? else {
            return Ok(None);
        };
        let worktree = read_worktree(&row).map_err(ApplyError::Domain)?;
        let removed = worktree_is_removed(child_worktree(
            &worktree,
            &agent,
            (
                agent.owner.as_str(),
                sandbox.id.as_str(),
                workspace.id.as_str(),
            ),
        ));
        Ok(removed.then_some((sandbox, diagnostic)))
    }
}

/// The failed Agent whose slot was purged without a surviving process.
// formal: blocked — Name the failed Agent with its complete purge proof. | BSON | No choice here. The filter holds the comparison. | repository_failure::an_unreachable_retirement_says_so
pub fn purged_agent_filter(sandbox_id: &str, agent_id: &str) -> Document {
    doc! {
        "_id": agent_id, "sandbox_id": sandbox_id, "status": "failed",
        "startup_failure_receipt.purge_proof.kind": "agent_slot",
        "startup_failure_receipt.purge_proof.slot": agent_id,
        "startup_failure_receipt.purge_proof.surviving_processes": 0_i64,
        "startup_failure_receipt.sandbox_event.sandbox_id": sandbox_id,
        "op_lease.op_id": {"$exists": false}
    }
}

/// The log entry that was recorded with the failure. An unreadable entry only
/// loses the more exact text.
// formal: blocked — Decode the entry of the receipt. | BSON | No choice here. | repository_failure::an_unreadable_log_entry_keeps_the_failure
pub fn recorded_entry(row: &Document) -> Option<AgentLogEntry> {
    let receipt = row.get_document("startup_failure_receipt").ok()?;
    let entry = receipt.get("agent_log")?;
    mongodb::bson::deserialize_from_bson(entry.clone()).ok()
}

/// Whether the Agent of this operation failed before anything ran for it.
// formal: blocked — Borrow the named fields of the Agent and its first message. | Layer 2 Agent aggregate | Decided by sandbox_transactions::repository_failure::rules::agent_failed_before_dispatch. | repository_failure::only_an_agent_that_never_ran_is_ended
pub fn failed_before_dispatch(agent: &Agent, operation: TaskOperation<'_>) -> bool {
    let conversation = &agent.conversation;
    let failed = FailedAgent {
        origin_operation: agent_operation(agent),
        operation_id: operation.id,
        owner: agent.owner.as_str(),
        operation_owner: operation.owner,
        sandbox_id: agent.sandbox_id.as_str(),
        recorded_sandbox: operation.sandbox_id,
        agent_id: agent.id.as_str(),
        recorded_agent: operation.agent_id,
        status: agent.status,
        has_failure: agent.failure.is_some(),
        was_ready: agent.ready_at.is_some(),
        has_generation: conversation.runtime_generation.is_some(),
        has_conversation: conversation.conversation_id.is_some(),
        has_turn: conversation.active_turn.is_some(),
        has_operation: conversation.operation.is_some(),
        has_queue: !conversation.queued_messages.is_empty(),
    };
    let first = conversation
        .first_message
        .as_ref()
        .map(|first| FailedMessage {
            state: message_state(first.state),
            attempt: first.attempt,
            is_valid: first.validate().is_ok(),
            code: first.failure.as_ref().map(|failure| failure.code.as_str()),
        });
    agent_failed_before_dispatch(failed, first)
}
