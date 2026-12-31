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
    Client,
};

use crate::agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError};
use crate::agent_log_storage::publication_admission::PublicationIdentity;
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

/// What the application lends: its readers, its live count, the evidence that it carries and its log writer.
pub trait WorktreeRecoveryPort: Sync + 'static {
    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError>;
    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError>;
    /// Compare every field that an Agent keeps for its whole life.
    fn same_agent(current: &Agent, expected: &Agent) -> bool;
    /// Count the live Agents of one Workspace in the caller's transaction.
    fn live_agents<'a>(
        &'a self,
        scope: &'a mut TransactionScope<'_>,
        sandbox: &'a SandboxId,
        workspace: &'a WorkspaceId,
    ) -> BoxFuture<'a, Result<u64, TransactionLogError>>;
    /// Guard a Failed Agent by its last fence.
    fn failed_agent_filter(
        id: &str,
        fence: Option<u64>,
        predicate: Document,
    ) -> Result<Document, String>;
    fn carry_checkpoint(
        row: &Document,
        current: &Agent,
        next: &Agent,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError>;
    fn carry_integrity(
        row: &Document,
        current: &Agent,
        next: &Agent,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError>;
    fn publish<'a>(
        &'a self,
        scope: &'a mut TransactionScope<'_>,
        publication: RecoveredPublication<'a>,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>>;
    /// Finish the proof of an uncertain commit even when the caller goes away.
    fn settle(
        proof: BoxFuture<'static, Result<Agent, Domain>>,
    ) -> BoxFuture<'static, Result<Result<Agent, Domain>, String>>;
}

// formal: core — Commit one recovery in at most sixteen attempts and prove an uncertain commit. | MongoDB client, session and task-local work authority | The Kit reports the label of a driver error and the outcome of the commit. Also decided by agent_worktree_recovery::rules::uncertain_commit. | agent_worktree_recovery::rules::attempt_end
pub async fn begin<P: WorktreeRecoveryPort>(
    client: &Client,
    store: &CoreStore,
    port: &P,
    request: RecoveryRequest<'_>,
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
        let result = apply(store, port, request, &mut scope).await;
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
                        P::settle(Box::pin(async move {
                            records::reconcile::<P>(&client, &store, &written, at).await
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
async fn apply<P: WorktreeRecoveryPort>(
    store: &CoreStore,
    port: &P,
    request: RecoveryRequest<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<(Agent, Option<AgentWorktreeRecoveryMutation>), ApplyError> {
    let current = records::load::<P>(store, request.agent, request.caller, scope).await?;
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
    records::fence_parents(store, &current, scope).await?;
    let live = port
        .live_agents(
            scope,
            &current.agent.sandbox_id,
            &current.agent.workspace_id,
        )
        .await?;
    let mutation = plan(counted_agents(live))?.ok_or(Domain::WorktreeRecoveryConflict)?;
    records::replace(store, port, &current, &mutation, scope).await?;
    Ok((mutation.agent.clone(), Some(mutation)))
}

// formal: no decision — Report a driver failure as unavailable.
fn unavailable(error: mongodb::error::Error) -> Domain {
    Domain::Unavailable(error.to_string())
}
