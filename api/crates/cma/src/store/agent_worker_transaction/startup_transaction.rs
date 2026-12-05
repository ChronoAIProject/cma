//! Admit startup writers before MongoDB opens their transaction snapshot.

use super::{MongoSandboxStore, SandboxStoreError, TransactionScope};
use crate::store::{
    contention::backoff,
    sandbox_mongo::{
        abort_with_acknowledgment, commit_transaction, confirm_precommit_abort, is_transient,
        CommitOutcome,
    },
    transaction_terminal::{with_member_permit_until_settled, AdmittedTransaction},
};
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{execution_authority, STORE_DEADLINE_MS};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

pub(in crate::store) enum Outcome<T> {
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

pub(in crate::store) fn cutoff(operation_deadline_ms: Option<i64>) -> Instant {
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
pub(in crate::store) fn run<'a, C: Sync, T: Send + 'a>(
    store: &'a MongoSandboxStore,
    member: &'a str,
    operation: &'static str,
    deadline: Instant,
    attempts: usize,
    context: &'a C,
    stage: impl for<'s> Fn(
            &'s C,
            TransactionScope<'s>,
        ) -> BoxFuture<'s, Result<(T, bool), GuardedWriteError>>
        + Send
        + Sync
        + 'a,
) -> BoxFuture<'a, Result<Outcome<T>, SandboxStoreError>> {
    Box::pin(run_attempts(
        store, member, operation, deadline, attempts, context, stage,
    ))
}

async fn run_attempts<C: Sync, T: Send>(
    store: &MongoSandboxStore,
    member: &str,
    operation: &'static str,
    deadline: Instant,
    attempts: usize,
    context: &C,
    stage: impl for<'s> Fn(
            &'s C,
            TransactionScope<'s>,
        ) -> BoxFuture<'s, Result<(T, bool), GuardedWriteError>>
        + Send
        + Sync,
) -> Result<Outcome<T>, SandboxStoreError> {
    for attempt in 0..attempts {
        if timeout_at(deadline, backoff(attempt)).await.is_err() || Instant::now() >= deadline {
            return Ok(Outcome::Deadline);
        }
        let permit = match &store.agent_ownership {
            Some(ownership) => match ownership
                .admit_member_write(member, deadline, operation)
                .await
            {
                Ok(permit) => permit,
                Err(_) => return Ok(Outcome::Deadline),
            },
            None => None,
        };
        let mut session = match timeout_at(deadline, store.client.start_session()).await {
            Ok(result) => result.map_err(unavailable)?,
            Err(_) => return Ok(Outcome::Deadline),
        };
        if Instant::now() >= deadline {
            return Ok(Outcome::Deadline);
        }
        let admission = Some(AdmittedTransaction::with_permit(permit, &session));
        let result = with_member_permit_until_settled(
            admission,
            async {
                let staged = timeout_at(deadline, async {
                    let scope = TransactionScope::start(&mut session).await?;
                    stage(context, scope).await
                })
                .await;
                let result = match staged {
                    Ok(result) => result,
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
                    Err(GuardedWriteError::Mongo(error))
                        if is_transient(&error) && confirm_precommit_abort(&mut session).await =>
                    {
                        Ok(Attempt::Aborted(error))
                    }
                    Err(GuardedWriteError::Mongo(error)) => Err(unavailable(error)),
                    Err(GuardedWriteError::Invalid(error)) => {
                        Err(SandboxStoreError::Corrupt(error))
                    }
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
            Attempt::Commit(_, CommitOutcome::Failed(error)) => return Err(unavailable(error)),
            Attempt::Commit(_, CommitOutcome::Retry(error)) | Attempt::Aborted(error) => error,
            Attempt::Deadline => return Ok(Outcome::Deadline),
        };
        tracing::debug!(
            operation,
            attempt,
            "Retryable Agent startup transaction aborted"
        );
        if attempt + 1 == attempts {
            return Ok(Outcome::Exhausted(error));
        }
    }
    unreachable!("startup writers have a positive attempt budget")
}

pub(in crate::store) fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

pub(in crate::store) fn deadline_error() -> SandboxStoreError {
    unavailable("Agent startup transaction timed out")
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
