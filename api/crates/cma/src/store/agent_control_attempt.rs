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
use cma_core_store::agent_control_attempt::{
    self as control,
    rules::{
        aborted_attempt, attempt_error, attempt_label, attempt_next, attempt_repeats,
        attempt_settled, authority_accepted, body_step, committed_attempt, failed_start,
        last_error, reported_error, stage_label, stage_limit, stage_time, unchanged_attempt,
        BodyStep, CommitReply, Next,
    },
    Attempt,
};
pub(super) use cma_core_store::agent_control_attempt::{Body, Completion, Stage};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{execution_authority, Authority, STORE_DEADLINE_MS};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthority};
use layer2_core::AgentId;
use mongodb::{error::Error, ClientSession};
use std::time::Duration;
use tokio::time::{sleep, timeout, timeout_at, Instant};

/// The error of a transaction body, with the conversions that its callers need.
pub(super) struct BodyError(control::BodyError);

impl From<SandboxStoreError> for BodyError {
    fn from(error: SandboxStoreError) -> Self {
        Self(control::BodyError::Domain(error))
    }
}

impl From<Error> for BodyError {
    fn from(error: Error) -> Self {
        Self(control::BodyError::Driver(error))
    }
}

impl From<FenceError> for BodyError {
    fn from(error: FenceError) -> Self {
        match error {
            FenceError::Domain(error) => error.into(),
            FenceError::Driver(error) => Self(control::BodyError::Fence(error)),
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
    pub(super) fn into_store(self) -> SandboxStoreError {
        stored(self.0)
    }
}

fn stored(error: control::BodyError) -> SandboxStoreError {
    reported_error(error, unavailable, |error| {
        FenceError::Driver(error).into_store()
    })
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
        let mut until = start
            + Duration::from_millis(stage_time(
                stage_limit(stage, lease.lease_until_ms, lease.deadline_at_ms),
                mongodb::bson::DateTime::now().timestamp_millis(),
                STORE_DEADLINE_MS,
            ));
        for work in WorkAuthority::current()? {
            until = until.min(work.deadline()?);
        }
        let authority = execution_authority();
        let held = authority
            .as_ref()
            .map(|authority| authority.token.agent_id.as_str());
        if !authority_accepted(self.agent_ownership.is_some(), held, agent.as_str()) {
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
            let label = stage_label(stage);
            let waiting = Instant::now();
            let permit = match (&self.agent_ownership, &authority) {
                (Some(ownership), Some(authority)) => ownership
                    .admit_member_write(&authority.token.instance_id, until, label)
                    .await
                    .map_err(|_| SandboxStoreError::Conflict)?,
                _ => None,
            };
            let queue_ms = waiting.elapsed().as_millis() as u64;
            let session = timeout_at(until, self.client.start_session())
                .await
                .map_err(|_| SandboxStoreError::Conflict)?
                .map_err(unavailable)?;
            let mut session = crate::store::transaction_terminal::GuardedSession::from(session);
            let guard = AdmittedTransaction::with_permit(permit, &session);
            let attempt = join_cleanup(async {
                let result = with_member_permit_until_settled(
                    Some(guard),
                    Box::pin(run_attempt(
                        &mut session,
                        until,
                        authority.as_deref(),
                        &context,
                        &body,
                    )),
                    attempt_settled,
                )
                .await;
                drop(session);
                result
            })
            .await;
            let disposition = attempt_label(&attempt);
            let driver_error = attempt_error(&attempt);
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
            match attempt_next(attempt) {
                Next::Return(result) => return result.map_err(stored),
                Next::Again(error) => previous = Some(error),
            }
        }
        Err(stored(last_error(previous, SandboxStoreError::Conflict)))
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
        Ok(Err(failure)) => {
            return failed_start(
                BodyError::from(failure.error).0,
                failure.confirmed_fence_abort,
            )
        }
        Err(_) => {
            return abort_error(session, BodyError::from(SandboxStoreError::Conflict).0).await
        }
    };
    let outcome = timeout_at(until, body(context, scope))
        .await
        .ok()
        .map(|result| result.map_err(|error| error.0));
    let write = match body_step(outcome, live(until, authority), SandboxStoreError::Conflict) {
        BodyStep::Commit(write) => write,
        BodyStep::Leave(result) => {
            let limit = Duration::from_millis(STORE_DEADLINE_MS);
            let ended = timeout(limit, session.abort_guarded()).await.ok();
            return unchanged_attempt(result, ended, SandboxStoreError::Conflict);
        }
        BodyStep::Abort(error) => return abort_error(session, error).await,
    };
    let reply = match timeout_at(until, commit_transaction(session)).await {
        Ok(CommitOutcome::Committed) => CommitReply::Committed,
        Ok(CommitOutcome::Unknown(error)) => CommitReply::Unknown(error),
        Ok(CommitOutcome::Retry(error)) => CommitReply::Retry(error),
        Ok(CommitOutcome::Failed(error)) => CommitReply::Failed(error),
        Err(_) => CommitReply::Late(Error::custom("Agent control commit deadline elapsed")),
    };
    committed_attempt(
        write,
        reply,
        is_transaction_write_conflict,
        session.operation_time(),
    )
}

async fn abort_error<T, W>(
    session: &mut ClientSession,
    error: control::BodyError,
) -> Attempt<T, W> {
    let limit = Duration::from_millis(STORE_DEADLINE_MS);
    // A write conflict runs again, so its abort needs the acknowledgement of the server.
    let confirmed = if attempt_repeats(&error, is_transaction_write_conflict) {
        matches!(
            timeout(limit, confirm_precommit_abort(session)).await,
            Ok(true)
        )
    } else {
        matches!(timeout(limit, session.abort_guarded()).await, Ok(Ok(())))
    };
    if !confirmed {
        tracing::warn!("Agent control precommit abort was not acknowledged");
    }
    aborted_attempt(error, is_transaction_write_conflict, confirmed)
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
