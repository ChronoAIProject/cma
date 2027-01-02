//! Admit startup writers before MongoDB opens their transaction snapshot.

use super::{MongoSandboxStore, SandboxStoreError, TransactionScope};
use crate::store::{
    agent_ownership::MongoAgentOwnership,
    contention::backoff,
    member_write_diagnostics::driver_code,
    sandbox_mongo::{commit_transaction, confirm_precommit_abort, is_transient, CommitOutcome},
    transaction_terminal::{run_admitted_until_settled, AdmittedTransaction},
};
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_core_store::operation_rules::startup_custody_rules::{
    startup_postimage, unknown_startup_step, UnknownFacts, UnknownStep, WrittenStartup,
};
use cma_core_store::transaction_terminal::publication::abort_with_activity;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{execution_authority, STORE_DEADLINE_MS};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::AgentStartupClaim};
use mongodb::bson::{doc, Document, Timestamp};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

pub(crate) type Outcome<T> =
    cma_operation_runner::fenced_timeout::start_agent_rules::StartupTransaction<
        T,
        mongodb::error::Error,
    >;

pub(crate) struct Observed<T> {
    pub(crate) outcome: Outcome<T>,
    pub(crate) operation_time: Option<Timestamp>,
}

impl<T> Observed<T> {
    // formal: no decision — Carry an answered attempt without a readback timestamp.
    fn answered(outcome: Outcome<T>) -> Self {
        Self {
            outcome,
            operation_time: None,
        }
    }
}

enum Attempt<T> {
    Settled(T),
    Commit(T, CommitOutcome, Option<Timestamp>),
    Aborted(mongodb::error::Error),
    Deadline,
}

pub(crate) fn cutoff(operation_deadline_ms: Option<i64>) -> Instant {
    let now = Instant::now();
    let budget = Duration::from_millis(STORE_DEADLINE_MS);
    let remaining = operation_deadline_ms.map_or(budget, |deadline| {
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        Duration::from_millis(deadline.saturating_sub(now_ms).max(0) as u64).min(budget)
    });
    let local = now + remaining;
    execution_authority()
        .and_then(|authority| authority.established_deadline())
        .map_or(local, |authority| local.min(authority))
}

#[inline(never)]
pub(in crate::store) fn run<'a, C: Sync, T: Send + 'static>(
    store: &'a MongoSandboxStore,
    member: &'a str,
    operation: &'static str,
    deadline: Instant,
    context: &'a C,
    stage: impl for<'s> Fn(
            &'s C,
            TransactionScope<'s>,
        ) -> BoxFuture<'s, Result<(T, bool), GuardedWriteError>>
        + Send
        + Sync
        + 'a,
) -> BoxFuture<'a, Result<Observed<T>, SandboxStoreError>> {
    run_boxed(
        (&store.client, store.agent_ownership.as_deref()),
        member,
        operation,
        deadline,
        context,
        |_| None,
        move |context, scope| {
            let staged = stage(context, scope);
            Box::pin(async move { staged.await.map_err(WriteError::from) })
        },
    )
}

#[inline(never)]
pub(crate) fn run_boxed<'a, C: Sync, T: Send + 'a>(
    target: (&'a mongodb::Client, Option<&'a MongoAgentOwnership>),
    member: &'a str,
    operation: &'static str,
    deadline: Instant,
    context: &'a C,
    refuse: impl Fn(&C) -> Option<T> + Send + Sync + 'a,
    stage: impl for<'s> Fn(&'s C, TransactionScope<'s>) -> BoxFuture<'s, Result<(T, bool), WriteError>>
        + Send
        + Sync
        + 'a,
) -> BoxFuture<'a, Result<Observed<T>, SandboxStoreError>> {
    Box::pin(run_attempts(
        target, member, operation, deadline, context, refuse, stage,
    ))
}

pub(crate) enum WriteError {
    Driver(mongodb::error::Error),
    Store(SandboxStoreError),
}

impl From<mongodb::error::Error> for WriteError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl From<SandboxStoreError> for WriteError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Store(error)
    }
}

impl From<GuardedWriteError> for WriteError {
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(error) => Self::Store(SandboxStoreError::Corrupt(error)),
        }
    }
}

async fn run_attempts<C: Sync, T: Send>(
    (client, ownership): (&mongodb::Client, Option<&MongoAgentOwnership>),
    member: &str,
    operation: &'static str,
    deadline: Instant,
    context: &C,
    refuse: impl Fn(&C) -> Option<T> + Send + Sync,
    stage: impl for<'s> Fn(&'s C, TransactionScope<'s>) -> BoxFuture<'s, Result<(T, bool), WriteError>>
        + Send
        + Sync,
) -> Result<Observed<T>, SandboxStoreError> {
    let mut last_abort = None;
    let mut attempt = 0;
    loop {
        if timeout_at(deadline, backoff(attempt)).await.is_err() || Instant::now() >= deadline {
            return Ok(deadline_outcome(last_abort));
        }
        let permit = match ownership {
            Some(ownership) => match ownership
                .admit_member_write(member, deadline, operation)
                .await
            {
                Ok(permit) => permit,
                Err(_) => return Ok(deadline_outcome(last_abort)),
            },
            None => None,
        };
        let session = match timeout_at(deadline, client.start_session()).await {
            Ok(result) => result.map_err(unavailable)?,
            Err(_) => return Ok(deadline_outcome(last_abort)),
        };
        let mut session = crate::store::transaction_terminal::GuardedSession::from(session);
        if Instant::now() >= deadline {
            return Ok(deadline_outcome(last_abort));
        }
        let admission = Some(AdmittedTransaction::with_permit(permit, &session));
        let result = run_admitted_until_settled(
            admission,
            || async {
                let staged = timeout_at(deadline, async {
                    match TransactionScope::start_agent_control_with_activity(&mut session).await {
                        Ok((scope, initial_activity)) => match refuse(context) {
                            Some(value) => Ok((Ok((value, false)), initial_activity)),
                            None => Ok((stage(context, scope).await, true)),
                        },
                        Err(error) => Err(error),
                    }
                })
                .await;
                let (result, may_have_sent) = match staged {
                    Ok(Ok(result)) => result,
                    Ok(Err(failure)) if failure.confirmed_fence_abort => {
                        return Ok(Attempt::Aborted(failure.error));
                    }
                    Ok(Err(failure)) => return Err(driver_error(failure.error)),
                    Err(_) => return Ok(Attempt::Deadline),
                };
                match result {
                    Ok((value, true)) if Instant::now() < deadline => {
                        // A commit already in flight must settle on the same session.
                        let outcome = commit_transaction(&mut session).await;
                        Ok(Attempt::Commit(value, outcome, session.operation_time()))
                    }
                    Ok((_, true)) => Ok(Attempt::Deadline),
                    Ok((value, false)) => {
                        abort_with_activity(&mut session, may_have_sent)
                            .await
                            .map_err(unavailable)?;
                        Ok(Attempt::Settled(value))
                    }
                    Err(WriteError::Driver(error))
                        if is_transient(&error) && confirm_precommit_abort(&mut session).await =>
                    {
                        Ok(Attempt::Aborted(error))
                    }
                    Err(WriteError::Driver(error)) => Err(driver_error(error)),
                    Err(WriteError::Store(error)) => Err(error),
                }
            },
            |result| {
                matches!(
                    result,
                    Ok(Attempt::Settled(_)
                        | Attempt::Aborted(_)
                        | Attempt::Commit(
                            _,
                            CommitOutcome::Committed | CommitOutcome::Retry(_),
                            _
                        ))
                )
            },
        )
        .await?;
        let error = match result {
            Attempt::Settled(value) | Attempt::Commit(value, CommitOutcome::Committed, _) => {
                return Ok(Observed::answered(Outcome::Settled(value)));
            }
            Attempt::Commit(value, CommitOutcome::Unknown(error), operation_time) => {
                return Ok(Observed {
                    outcome: Outcome::Unknown(value, error),
                    operation_time,
                });
            }
            Attempt::Commit(_, CommitOutcome::Failed(error), _) => return Err(driver_error(error)),
            Attempt::Commit(_, CommitOutcome::Retry(error), _) | Attempt::Aborted(error) => error,
            Attempt::Deadline => return Ok(deadline_outcome(last_abort)),
        };
        tracing::debug!(
            operation,
            attempt,
            driver_code = driver_code(&error),
            "Retryable Agent startup transaction aborted"
        );
        last_abort = Some(error);
        attempt += 1;
    }
}

fn deadline_outcome<T>(last_abort: Option<mongodb::error::Error>) -> Observed<T> {
    Observed::answered(last_abort.map_or(Outcome::Deadline, Outcome::Exhausted))
}

pub(crate) const WRITE_CONFLICT: &str = "Agent startup MongoDB WriteConflict (112)";
pub(crate) const TRANSIENT_ABORT: &str = "Agent startup MongoDB TransientTransactionError";
pub(crate) const UNKNOWN_COMMIT: &str = "Agent startup MongoDB commit outcome unknown";
pub(crate) const DEADLINE: &str = "Agent startup transaction timed out";

pub(crate) fn driver_error(error: mongodb::error::Error) -> SandboxStoreError {
    use mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT;
    let code = driver_code(&error);
    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) {
        return unavailable(UNKNOWN_COMMIT);
    }
    if code == Some(112) {
        return unavailable(WRITE_CONFLICT);
    }
    if is_transient(&error) {
        return unavailable(TRANSIENT_ABORT);
    }
    unavailable(error)
}

pub(in crate::store) fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

pub(crate) fn deadline_error() -> SandboxStoreError {
    unavailable(DEADLINE)
}

pub(in crate::store) async fn confirm_starting_postimage(
    store: &MongoSandboxStore,
    filter: mongodb::bson::Document,
    operation_time: Option<Timestamp>,
) -> Result<bool, SandboxStoreError> {
    cma_kit_mongo::guarded::read_after_unknown_commit(
        &store.client,
        &store.agents,
        operation_time,
        filter,
        Duration::from_millis(STORE_DEADLINE_MS),
    )
    .await
    .map(|row| row.is_some())
    .map_err(unavailable)
}

// formal: blocked — Confirm the original claim or renewal before accepting its unanswered commit. | MongoDB majority primary read and task-local authority | unknown_startup_step asks for the exact live postimage first and samples the receiver only when the owned row matched. | store::agent_worker_transaction::prepared_open_ready_tests::startup_claim_fence::startup_claim_and_renewal_reconcile_exact_lost_acknowledgements
pub(in crate::store) async fn confirm_unknown_startup<Error>(
    store: &MongoSandboxStore,
    written: Option<(&AgentStartupClaim, &ActiveOpLease)>,
    operation_time: Option<Timestamp>,
    encoding_error: impl Fn(String) -> Error,
) -> Result<bool, Error>
where
    Error: From<SandboxStoreError>,
{
    let mut facts = UnknownFacts {
        written: written.as_ref(),
        shown: None,
        owned: store.agent_ownership.is_some(),
        current: None,
    };
    loop {
        match unknown_startup_step(&facts) {
            UnknownStep::ReadPostimage((claim, lease)) => {
                let filter = starting_postimage_filter(claim, lease).map_err(&encoding_error)?;
                facts.shown =
                    Some(confirm_starting_postimage(store, filter, operation_time).await?);
            }
            UnknownStep::AskReceiver => {
                facts.current = Some(execution_authority().is_some_and(|owner| owner.is_current()));
            }
            UnknownStep::Accept(_) => return Ok(true),
            UnknownStep::Unknown => return Ok(false),
        }
    }
}

// formal: blocked — Encode the exact observed startup write for majority readback. | BSON serialization | startup_postimage supplies the original identifiers, complete lease and receiver epoch. MongoDB checks its own clock against the lease end. | store::agent_worker_transaction::prepared_open_ready_tests::startup_claim_fence::startup_claim_and_renewal_reconcile_exact_lost_acknowledgements
fn starting_postimage_filter(
    claim: &AgentStartupClaim,
    lease: &ActiveOpLease,
) -> Result<Document, String> {
    use crate::store::sandbox_mongo::record_bson;
    let terms = startup_postimage(WrittenStartup {
        agent: claim.agent.id.as_str(),
        owner: claim.agent.owner.as_str(),
        sandbox: claim.sandbox.id.as_str(),
        workspace: claim.workspace.id.as_str(),
        worktree: claim.worktree.id.as_str(),
        lease: record_bson(lease)?,
        receiver_epoch: record_bson(&claim.receiver_epoch)?,
    });
    let row = terms.row;
    Ok(doc! {
        "_id": row.agent, "status": terms.status, "owner": row.owner,
        "sandbox_id": row.sandbox, "workspace_id": row.workspace, "worktree_id": row.worktree,
        "op_lease": row.lease, "startup_receiver_epoch": row.receiver_epoch,
        "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
    })
}
