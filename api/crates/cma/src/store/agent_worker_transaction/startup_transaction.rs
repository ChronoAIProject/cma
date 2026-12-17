//! Admit startup writers before MongoDB opens their transaction snapshot.

use super::{MongoSandboxStore, SandboxStoreError, TransactionScope};
use crate::store::{
    agent_ownership::MongoAgentOwnership,
    contention::backoff,
    member_write_diagnostics::driver_code,
    sandbox_mongo::{
        abort_with_acknowledgment, commit_transaction, confirm_precommit_abort, is_transient,
        CommitOutcome,
    },
    transaction_terminal::{run_admitted_until_settled, AdmittedTransaction},
};
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{execution_authority, STORE_DEADLINE_MS};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

pub(crate) enum Outcome<T> {
    Settled(T),
    Unknown(T, mongodb::error::Error),
    Exhausted(mongodb::error::Error),
    Deadline,
}

enum Attempt<T> {
    Settled(T),
    Commit(T, CommitOutcome),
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
) -> BoxFuture<'a, Result<Outcome<T>, SandboxStoreError>> {
    run_boxed(
        (&store.client, store.agent_ownership.as_deref()),
        member,
        operation,
        deadline,
        context,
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
    stage: impl for<'s> Fn(&'s C, TransactionScope<'s>) -> BoxFuture<'s, Result<(T, bool), WriteError>>
        + Send
        + Sync
        + 'a,
) -> BoxFuture<'a, Result<Outcome<T>, SandboxStoreError>> {
    Box::pin(run_attempts(
        target, member, operation, deadline, context, stage,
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
    stage: impl for<'s> Fn(&'s C, TransactionScope<'s>) -> BoxFuture<'s, Result<(T, bool), WriteError>>
        + Send
        + Sync,
) -> Result<Outcome<T>, SandboxStoreError> {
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
                    match TransactionScope::start_agent_control(&mut session).await {
                        Ok(scope) => Ok(stage(context, scope).await),
                        Err(error) => Err(error),
                    }
                })
                .await;
                let result = match staged {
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
                        Ok(Attempt::Commit(
                            value,
                            commit_transaction(&mut session).await,
                        ))
                    }
                    Ok((_, true)) => Ok(Attempt::Deadline),
                    Ok((value, false)) => {
                        abort_with_acknowledgment(&mut session)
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
                        | Attempt::Commit(_, CommitOutcome::Committed | CommitOutcome::Retry(_)))
                )
            },
        )
        .await?;
        let error = match result {
            Attempt::Settled(value) | Attempt::Commit(value, CommitOutcome::Committed) => {
                return Ok(Outcome::Settled(value));
            }
            Attempt::Commit(value, CommitOutcome::Unknown(error)) => {
                return Ok(Outcome::Unknown(value, error));
            }
            Attempt::Commit(_, CommitOutcome::Failed(error)) => return Err(driver_error(error)),
            Attempt::Commit(_, CommitOutcome::Retry(error)) | Attempt::Aborted(error) => error,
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

fn deadline_outcome<T>(last_abort: Option<mongodb::error::Error>) -> Outcome<T> {
    last_abort.map_or(Outcome::Deadline, Outcome::Exhausted)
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
) -> Result<bool, SandboxStoreError> {
    use mongodb::options::{ReadConcern, ReadPreference};
    store
        .agents
        .find_one(filter)
        .read_concern(ReadConcern::majority())
        .selection_criteria(ReadPreference::Primary.into())
        .await
        .map(|row| row.is_some())
        .map_err(unavailable)
}
