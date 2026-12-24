//! Definitions that move to `cma-core-store`.

use super::*;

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

pub(super) async fn run_attempts<C: Sync, T: Send>(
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
