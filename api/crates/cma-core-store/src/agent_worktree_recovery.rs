//! Atomic successor allocation for an explicitly authorized failed Agent recovery.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    plan_agent_worktree_recovery,
    store::{AgentControlStoreError as Domain, SandboxStoreError},
    Agent, AgentWorktreeRecoveryContext, AgentWorktreeRecoveryMutation, Sandbox,
};
use layer2_core::{AgentId, Caller, SandboxId, WorkspaceId, WorktreeId};
use mongodb::{
    bson::{Binary, Document},
    Client, ClientSession,
};

use crate::agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError};
use crate::agent_log_storage::publication_admission::PublicationIdentity;
use crate::credit_standing::CreditPreflight;
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::workspace_admission_retry::retry_delay;
use crate::CoreStore;
use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};

pub mod records;
pub mod rules;
use records::ApplyError;
use rules::{
    attempt_end, counted_agents, uncertain_commit, AttemptEnd, AttemptFailure, UncertainCommit,
};

const RECOVERY_ATTEMPTS: usize = 16;

/// One authorized request for a new Worktree of a failed Agent.
#[derive(Clone, Copy)]
pub struct RecoveryRequest<'a> {
    pub agent: &'a AgentId,
    pub caller: &'a Caller,
    pub operation_id: &'a str,
    pub successor: &'a WorktreeId,
    pub now: &'a str,
}

/// The Agent of a recovery for the writer of the segmented Agent log.
pub struct RecoveredPublication<'a> {
    pub operation: PublicationIdentity,
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub result_digest: Binary,
    pub filter: Document,
    pub fields: Document,
}

/// Read the stored records of a recovery and compare an Agent with the one that was written.
#[derive(Clone, Copy)]
pub struct RecoveryReaders {
    pub agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    /// Compare every field that an Agent keeps for its whole life.
    pub same_agent: fn(&Agent, &Agent) -> bool,
}

/// Count the live Agents of one Workspace in the caller's transaction.
pub type CountLiveAgents<C> = for<'a, 's> fn(
    &'a C,
    &'a mut TransactionScope<'s>,
    &'a SandboxId,
    &'a WorkspaceId,
) -> BoxFuture<'a, Result<u64, TransactionLogError>>;

/// Write a recovered Agent through the writer of the segmented Agent log.
pub type PublishRecovery<C> = for<'a, 's> fn(
    &'a C,
    &'a mut TransactionScope<'s>,
    RecoveredPublication<'a>,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

/// What the write of a recovered Agent borrows from the application. `C` is its store.
pub struct RecoveryWriter<'c, C> {
    pub store: &'c C,
    pub credit: Option<&'c CreditPreflight>,
    pub check_parent_credit: for<'a> fn(
        &'a C,
        &'a mut ClientSession,
        &'a Sandbox,
        Option<&'a CreditPreflight>,
    ) -> BoxFuture<'a, Result<(), ApplyError>>,
    pub live_agents: CountLiveAgents<C>,
    /// Guard a Failed Agent by its last fence.
    pub failed_agent_filter: fn(&str, Option<u64>, Document) -> Result<Document, String>,
    pub publish: PublishRecovery<C>,
}

/// Finish the proof of an uncertain commit even when the caller goes away.
pub type SettleRecovery = fn(
    BoxFuture<'static, Result<Agent, Domain>>,
) -> BoxFuture<'static, Result<Result<Agent, Domain>, String>>;

// formal: core — Commit one recovery in at most sixteen attempts and prove an uncertain commit. | MongoDB client, session and task-local work authority | The Kit reports the label of a driver error and the outcome of the commit. Also decided by agent_worktree_recovery::rules::uncertain_commit. | agent_worktree_recovery::rules::attempt_end
pub async fn begin<C: Sync>(
    client: &Client,
    store: &CoreStore,
    request: RecoveryRequest<'_>,
    readers: RecoveryReaders,
    writer: RecoveryWriter<'_, C>,
    settle: SettleRecovery,
) -> Result<Agent, Domain> {
    let mut last_error = None;
    for attempt in 0..RECOVERY_ATTEMPTS {
        retry_delay(attempt).await;
        let mut session = client.start_session().await.map_err(unavailable)?;
        let mut scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) => {
                // Nothing was written yet, so no key can be taken.
                let failure = AttemptFailure::Driver {
                    transient: is_transient(&error),
                    duplicate: false,
                };
                if attempt_end(failure) == AttemptEnd::Again {
                    last_error = Some(error.to_string());
                    continue;
                }
                return Err(unavailable(error));
            }
        };
        let result = apply(store, request, readers, &writer, &mut scope).await;
        let session = scope.release();
        let (agent, mutation) = match result {
            Ok(value) => value,
            Err(error) => {
                let _ = session.abort_guarded().await;
                let failure = match &error {
                    ApplyError::Domain(_) => AttemptFailure::Refused,
                    ApplyError::Driver(error) => AttemptFailure::Driver {
                        transient: is_transient(error),
                        duplicate: is_duplicate_key(error),
                    },
                };
                match (attempt_end(failure), error) {
                    (AttemptEnd::Again, ApplyError::Driver(error)) => {
                        last_error = Some(error.to_string());
                        continue;
                    }
                    (AttemptEnd::Conflict, _) => return Err(Domain::WorktreeRecoveryConflict),
                    (_, ApplyError::Driver(error)) => return Err(unavailable(error)),
                    (_, ApplyError::Domain(error)) => return Err(error),
                }
            }
        };
        match commit_transaction(session).await {
            CommitOutcome::Committed => return Ok(agent),
            CommitOutcome::Retry(error) => last_error = Some(error.to_string()),
            CommitOutcome::Unknown(error) => {
                // Never allocate again after an uncertain commit. Prove the exact
                // archived request and both worktrees at one durable snapshot.
                return match uncertain_commit(mutation, session.operation_time()) {
                    UncertainCommit::Report => Err(unavailable(error)),
                    UncertainCommit::Untimed => Err(Domain::Unavailable(
                        "worktree recovery commit has no operation time".into(),
                    )),
                    UncertainCommit::Prove { written, at } => {
                        let (client, store) = (client.clone(), store.clone());
                        settle(Box::pin(async move {
                            records::reconcile(&client, &store, readers, &written, at).await
                        }))
                        .await
                        .map_err(Domain::Unavailable)?
                    }
                };
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(Domain::Unavailable(format!(
        "worktree recovery exhausted its transaction budget: {}",
        last_error.unwrap_or_else(|| "no driver result".into())
    )))
}

// formal: core — Plan the recovery on the read records, fence the parents and write the plan. | MongoDB transaction and domain aggregates | plan_agent_worktree_recovery admits, replays or refuses. A replay ends before the count and the fences. | agent_worktree_recovery::rules::counted_agents
async fn apply<C: Sync>(
    store: &CoreStore,
    request: RecoveryRequest<'_>,
    readers: RecoveryReaders,
    writer: &RecoveryWriter<'_, C>,
    scope: &mut TransactionScope<'_>,
) -> Result<(Agent, Option<AgentWorktreeRecoveryMutation>), ApplyError> {
    let current = records::load(store, request.agent, request.caller, readers, scope).await?;
    let plan = |live_agents| {
        plan_agent_worktree_recovery(
            AgentWorktreeRecoveryContext {
                agent: &current.agent,
                worktree: &current.worktree,
                workspace: &current.workspace,
                sandbox: &current.sandbox,
                caller: request.caller,
                live_agents,
            },
            request.operation_id,
            request.successor,
            request.now.into(),
        )
    };
    // Replay precedes quota and cleanup fences. Never resurrect a later deleted
    // Agent or consume another worktree number for the same durable operation.
    if plan(0)?.is_none() {
        return Ok((current.agent, None));
    }
    (writer.check_parent_credit)(writer.store, scope.session(), &current.sandbox, writer.credit)
        .await?;
    records::fence_parents(store, &current, scope).await?;
    let live = (writer.live_agents)(
        writer.store,
        scope,
        &current.agent.sandbox_id,
        &current.agent.workspace_id,
    )
    .await?;
    let mutation = plan(counted_agents(live))?.ok_or(Domain::WorktreeRecoveryConflict)?;
    records::replace(store, writer, &current, &mutation, scope).await?;
    Ok((mutation.agent.clone(), Some(mutation)))
}

// formal: no decision — Report a driver failure as unavailable.
fn unavailable(error: mongodb::error::Error) -> Domain {
    Domain::Unavailable(error.to_string())
}
