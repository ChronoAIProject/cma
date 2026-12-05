//! Transaction custody for scoped Agent control effects.
use super::agent_log_segments::transaction_scope::TransactionScope;
use super::agent_ownership::FenceError;
use super::sandbox_mongo::{
    commit_transaction, confirm_precommit_abort, is_transaction_write_conflict, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use super::transaction_terminal::{
    join_cleanup, with_member_permit_until_settled, AdmittedTransaction, GuardedTerminal as _,
};
use super::MongoSandboxStore;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{execution_authority, Authority, STORE_DEADLINE_MS};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthority};
use layer2_core::AgentId;
use mongodb::{bson::Timestamp, error::Error, ClientSession};
use std::time::Duration;
use tokio::time::{sleep, timeout, timeout_at, Instant};

#[derive(Clone, Copy)]
pub(super) enum Stage {
    RestartDispatch,
    RestartReady,
    RestartRollbackReserve,
    RestartRollbackSettle,
    Delete,
    OwnerStop,
}

impl Stage {
    fn label(self) -> &'static str {
        match self {
            Self::RestartDispatch => "restart_dispatch",
            Self::RestartReady => "restart_ready",
            Self::RestartRollbackReserve => "restart_rollback_reserve",
            Self::RestartRollbackSettle => "restart_rollback_settle",
            Self::Delete => "delete_settle",
            Self::OwnerStop => "owner_stop_settle",
        }
    }
}

pub(super) fn is_effect_operation(operation: &str) -> bool {
    [
        Stage::RestartDispatch,
        Stage::RestartReady,
        Stage::RestartRollbackReserve,
        Stage::RestartRollbackSettle,
        Stage::Delete,
        Stage::OwnerStop,
    ]
    .into_iter()
    .any(|stage| stage.label() == operation)
}

pub(super) enum BodyError {
    Domain(SandboxStoreError),
    Driver(Error),
    Fence(Error),
}

impl From<SandboxStoreError> for BodyError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<Error> for BodyError {
    fn from(error: Error) -> Self {
        Self::Driver(error)
    }
}

impl From<FenceError> for BodyError {
    fn from(error: FenceError) -> Self {
        match error {
            FenceError::Domain(error) => error.into(),
            FenceError::Driver(error) => Self::Fence(error),
        }
    }
}

impl From<cma_am_mongo_primitives::guarded::GuardedWriteError> for BodyError {
    fn from(error: cma_am_mongo_primitives::guarded::GuardedWriteError) -> Self {
        use cma_am_mongo_primitives::guarded::GuardedWriteError;
        match error {
            GuardedWriteError::Mongo(error) => error.into(),
            GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail).into(),
        }
    }
}

impl BodyError {
    fn driver(&self) -> Option<&Error> {
        match self {
            Self::Driver(error) | Self::Fence(error) => Some(error),
            Self::Domain(_) => None,
        }
    }

    fn retryable(&self) -> bool {
        self.driver().is_some_and(is_transaction_write_conflict)
    }

    pub(super) fn into_store(self) -> SandboxStoreError {
        match self {
            Self::Domain(error) => error,
            Self::Driver(error) => unavailable(error),
            Self::Fence(error) => FenceError::Driver(error).into_store(),
        }
    }
}

pub(super) enum Body<T, W> {
    Unchanged(T),
    Write(W),
}

pub(super) enum Completion<T, W> {
    Unchanged(T),
    Committed(W),
    Unknown {
        write: W,
        error: Error,
        operation_time: Option<Timestamp>,
    },
}

enum Attempt<T, W> {
    Finished(Result<Completion<T, W>, BodyError>),
    Retry(BodyError),
    UnconfirmedAbort(BodyError),
    UnconfirmedCommit(Completion<T, W>),
}

impl<T, W> Attempt<T, W> {
    fn settled(&self) -> bool {
        !matches!(self, Self::UnconfirmedAbort(_) | Self::UnconfirmedCommit(_))
    }
}

impl MongoSandboxStore {
    pub(super) async fn run_agent_control_transaction<C: Send + Sync, T: Send, W: Send>(
        &self,
        agent: &AgentId,
        lease: &ActiveOpLease,
        stage: Stage,
        context: C,
        body: impl for<'session> Fn(
                &'session C,
                TransactionScope<'session>,
            ) -> BoxFuture<'session, Result<Body<T, W>, BodyError>>
            + Send
            + Sync,
    ) -> Result<Completion<T, W>, SandboxStoreError> {
        let start = Instant::now();
        let mut until = start + Duration::from_millis(STORE_DEADLINE_MS);
        let phase_limit = match stage {
            Stage::RestartDispatch | Stage::RestartReady => {
                lease.lease_until_ms.min(lease.deadline_at_ms)
            }
            Stage::RestartRollbackReserve
            | Stage::RestartRollbackSettle
            | Stage::Delete
            | Stage::OwnerStop => lease.lease_until_ms,
        };
        until = until.min(
            start
                + Duration::from_millis(
                    u64::try_from(
                        phase_limit
                            .saturating_sub(mongodb::bson::DateTime::now().timestamp_millis()),
                    )
                    .unwrap_or_default()
                    .min(STORE_DEADLINE_MS),
                ),
        );
        for work in WorkAuthority::current()? {
            until = until.min(work.deadline()?);
        }
        let authority = execution_authority();
        if self.agent_ownership.is_some()
            && !authority
                .as_ref()
                .is_some_and(|authority| authority.token.agent_id == *agent)
        {
            return Err(SandboxStoreError::Conflict);
        }
        if let Some(authority) = &authority {
            until = until.min(
                authority
                    .established_deadline()
                    .ok_or(SandboxStoreError::Conflict)?,
            );
        }
        let jitter = uuid::Uuid::new_v4().as_u128() as u64;
        let mut previous = None;
        for index in 0..TRANSACTION_ATTEMPTS {
            if index > 0
                && timeout_at(until, sleep(super::contention::delay(index, jitter)))
                    .await
                    .is_err()
            {
                break;
            }
            if !live(until, authority.as_deref()) {
                break;
            }
            let label = stage.label();
            let waiting = Instant::now();
            let permit = match (&self.agent_ownership, &authority) {
                (Some(ownership), Some(authority)) => ownership
                    .admit_member_write(&authority.token.instance_id, until, label)
                    .await
                    .map_err(|_| SandboxStoreError::Conflict)?,
                _ => None,
            };
            let queue_ms = waiting.elapsed().as_millis() as u64;
            let mut session = timeout_at(until, self.client.start_session())
                .await
                .map_err(|_| SandboxStoreError::Conflict)?
                .map_err(unavailable)?;
            let guard = AdmittedTransaction::with_permit(permit, &session);
            let attempt = join_cleanup(with_member_permit_until_settled(
                Some(guard),
                Box::pin(run_attempt(
                    &mut session,
                    until,
                    authority.as_deref(),
                    &context,
                    &body,
                )),
                Attempt::settled,
            ))
            .await;
            let (disposition, driver_error) = match &attempt {
                Attempt::Finished(Ok(Completion::Committed(_))) => ("committed", None),
                Attempt::Finished(Ok(Completion::Unknown { error, .. })) => {
                    ("commit_readback", Some(error))
                }
                Attempt::Finished(Ok(Completion::Unchanged(_))) => ("unchanged", None),
                Attempt::Finished(Err(error)) => ("failed", error.driver()),
                Attempt::Retry(error) => ("retry_write_conflict", error.driver()),
                Attempt::UnconfirmedAbort(error) => ("abort_unconfirmed", error.driver()),
                Attempt::UnconfirmedCommit(_) => ("commit_timeout_readback", None),
            };
            tracing::debug!(
                stage = label,
                attempt = index + 1,
                fence = lease.op_fence,
                elapsed_ms = start.elapsed().as_millis() as u64,
                remaining_ms = until.saturating_duration_since(Instant::now()).as_millis() as u64,
                queue_ms,
                disposition,
                driver_code = ?driver_error.and_then(super::member_write_diagnostics::driver_code),
                transient = driver_error.is_some_and(super::sandbox_mongo::is_transient),
                unknown_commit = driver_error.is_some_and(|error| error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT)),
                "Agent control transaction attempt finished"
            );
            match attempt {
                Attempt::Finished(result) => return result.map_err(BodyError::into_store),
                Attempt::Retry(error) => previous = Some(error),
                Attempt::UnconfirmedAbort(error) => return Err(error.into_store()),
                Attempt::UnconfirmedCommit(completion) => return Ok(completion),
            }
        }
        Err(previous.map_or(SandboxStoreError::Conflict, BodyError::into_store))
    }
}

async fn run_attempt<C, T, W>(
    session: &mut ClientSession,
    until: Instant,
    authority: Option<&Authority>,
    context: &C,
    body: &impl for<'session> Fn(
        &'session C,
        TransactionScope<'session>,
    ) -> BoxFuture<'session, Result<Body<T, W>, BodyError>>,
) -> Attempt<T, W> {
    let scope = match timeout_at(until, TransactionScope::start_agent_control(session)).await {
        Ok(Ok(scope)) => scope,
        Ok(Err(failure)) if failure.confirmed_fence_abort => {
            return Attempt::Retry(failure.error.into())
        }
        Ok(Err(failure)) => return Attempt::UnconfirmedAbort(failure.error.into()),
        Err(_) => return abort_error(session, SandboxStoreError::Conflict.into()).await,
    };
    let result = timeout_at(until, body(context, scope))
        .await
        .unwrap_or_else(|_| Err(SandboxStoreError::Conflict.into()));
    let write = match result {
        Ok(Body::Write(write)) if live(until, authority) => write,
        Ok(Body::Unchanged(result)) => {
            return match timeout(
                Duration::from_millis(STORE_DEADLINE_MS),
                session.abort_guarded(),
            )
            .await
            {
                Ok(Ok(())) => Attempt::Finished(Ok(Completion::Unchanged(result))),
                Ok(Err(error)) => Attempt::UnconfirmedAbort(error.into()),
                Err(_) => Attempt::UnconfirmedAbort(SandboxStoreError::Conflict.into()),
            };
        }
        Ok(Body::Write(_)) => {
            return abort_error(session, SandboxStoreError::Conflict.into()).await
        }
        Err(error) => return abort_error(session, error).await,
    };
    match timeout_at(until, commit_transaction(session)).await {
        Ok(CommitOutcome::Committed) => Attempt::Finished(Ok(Completion::Committed(write))),
        Ok(CommitOutcome::Unknown(error)) => Attempt::Finished(Ok(Completion::Unknown {
            write,
            error,
            operation_time: session.operation_time(),
        })),
        Err(_) => Attempt::UnconfirmedCommit(Completion::Unknown {
            write,
            error: Error::custom("Agent control commit deadline elapsed"),
            operation_time: session.operation_time(),
        }),
        Ok(CommitOutcome::Retry(error)) if is_transaction_write_conflict(&error) => {
            Attempt::Retry(error.into())
        }
        Ok(CommitOutcome::Retry(error) | CommitOutcome::Failed(error)) => {
            Attempt::Finished(Err(error.into()))
        }
    }
}

async fn abort_error<T, W>(session: &mut ClientSession, error: BodyError) -> Attempt<T, W> {
    let limit = Duration::from_millis(STORE_DEADLINE_MS);
    if error.retryable() {
        if matches!(
            timeout(limit, confirm_precommit_abort(session)).await,
            Ok(true)
        ) {
            return Attempt::Retry(error);
        }
    } else if matches!(timeout(limit, session.abort_guarded()).await, Ok(Ok(()))) {
        return Attempt::Finished(Err(error));
    }
    tracing::warn!("Agent control precommit abort was not acknowledged");
    Attempt::UnconfirmedAbort(error)
}

fn live(until: Instant, authority: Option<&Authority>) -> bool {
    Instant::now() < until
        && authority.is_none_or(|authority| {
            authority.is_current()
                && execution_authority().is_some_and(|current| current.token == authority.token)
        })
        && WorkAuthority::current().is_ok()
}

fn unavailable(error: Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
