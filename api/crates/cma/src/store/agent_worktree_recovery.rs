//! Atomic successor allocation for an explicitly authorized failed Agent recovery.
use super::agent_log_segments::transaction_scope::TransactionScope;
use super::agent_worktree_recovery_records::{self as records, ApplyError};
use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, wait_for_reconciliation, CommitOutcome,
    MongoSandboxStore,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::sandbox::{
    plan_agent_worktree_recovery, store::AgentControlStoreError as Domain, Agent,
    AgentWorktreeRecoveryContext, AgentWorktreeRecoveryMutation,
};
use layer2_core::{AgentId, Caller, WorktreeId};

pub(super) async fn begin(
    store: &MongoSandboxStore,
    id: &AgentId,
    caller: &Caller,
    operation_id: &str,
    successor_id: &WorktreeId,
    now: String,
) -> Result<Agent, Domain> {
    let credit = store
        .credit_preflight_for_agent(id, caller)
        .await
        .ok()
        .flatten();
    let mut last_error = None;
    for attempt in 0..16 {
        super::workspace_admission::retry::retry_delay(attempt).await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => {
                last_error = Some(error.to_string());
                continue;
            }
            Err(error) => return Err(unavailable(error)),
        };
        let result = apply(
            store,
            id,
            caller,
            operation_id,
            successor_id,
            &now,
            credit.as_ref(),
            &mut scope,
        )
        .await;
        let session = scope.release();
        let (agent, mutation) = match result {
            Ok(value) => value,
            Err(error) => {
                let _ = session.abort_guarded().await;
                match error {
                    ApplyError::Driver(error) if is_transient(&error) => {
                        last_error = Some(error.to_string());
                        continue;
                    }
                    ApplyError::Driver(error) if is_duplicate_key(&error) => {
                        return Err(Domain::WorktreeRecoveryConflict)
                    }
                    ApplyError::Driver(error) => return Err(unavailable(error)),
                    ApplyError::Domain(error) => return Err(error),
                }
            }
        };
        match commit_transaction(session).await {
            CommitOutcome::Committed => return Ok(agent),
            CommitOutcome::Retry(error) => last_error = Some(error.to_string()),
            CommitOutcome::Unknown(error) => {
                // Never allocate again after an uncertain commit. Prove the exact
                // archived request and both worktrees at one durable snapshot.
                let Some(expected) = mutation else {
                    return Err(unavailable(error));
                };
                let timestamp = session.operation_time().ok_or_else(|| {
                    Domain::Unavailable("worktree recovery commit has no operation time".into())
                })?;
                let store = store.clone();
                return wait_for_reconciliation("agent worktree recovery", async move {
                    records::reconcile(&store, &expected, timestamp).await
                })
                .await
                .map_err(Domain::Unavailable)?;
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(Domain::Unavailable(format!(
        "worktree recovery exhausted its transaction budget: {}",
        last_error.unwrap_or_else(|| "no driver result".into())
    )))
}

async fn apply(
    store: &MongoSandboxStore,
    id: &AgentId,
    caller: &Caller,
    operation_id: &str,
    successor_id: &WorktreeId,
    now: &str,
    credit: Option<&CreditPreflight>,
    scope: &mut TransactionScope<'_>,
) -> Result<(Agent, Option<AgentWorktreeRecoveryMutation>), ApplyError> {
    let current = records::load(store, id, caller, scope).await?;
    let plan = |live_agents| {
        plan_agent_worktree_recovery(
            AgentWorktreeRecoveryContext {
                agent: &current.agent,
                worktree: &current.worktree,
                workspace: &current.workspace,
                sandbox: &current.sandbox,
                caller,
                live_agents,
            },
            operation_id,
            successor_id,
            now.into(),
        )
    };
    // Replay precedes quota and cleanup fences. Never resurrect a later deleted
    // Agent or consume another worktree number for the same durable operation.
    if plan(0)?.is_none() {
        return Ok((current.agent, None));
    }
    scope
        .check_parent_credit(store, &current.sandbox, credit)
        .await??;
    records::fence_parents(store, &current, scope).await?;
    let live = scope
        .live_agents(
            store,
            &current.agent.sandbox_id,
            &current.agent.workspace_id,
        )
        .await?;
    let mutation =
        plan(u8::try_from(live).unwrap_or(u8::MAX))?.ok_or(Domain::WorktreeRecoveryConflict)?;
    records::replace(store, &current, &mutation, scope).await?;
    Ok((mutation.agent.clone(), Some(mutation)))
}

fn unavailable(error: mongodb::error::Error) -> Domain {
    Domain::Unavailable(error.to_string())
}
