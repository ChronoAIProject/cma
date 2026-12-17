use super::*;

/// Concurrent same-owner retirements contend on `allocation_buckets`. Match
/// admission retry headroom with tight low-millisecond initial backoff so
/// bursts of 7-10 concurrent DELETEs resolve without 503s.
const RETIRE_TRANSACTION_ATTEMPTS: usize = 16;

pub(in crate::store::native_retirement_action) enum RetirementTransactionStart {
    Runner,
    CallerScope,
}

pub(in crate::store::native_retirement_action) enum RetirementAttemptError {
    Start(mongodb::error::Error),
    Body(ApplyError),
}

impl From<ApplyError> for RetirementAttemptError {
    fn from(error: ApplyError) -> Self {
        Self::Body(error)
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn retirement_transaction<T>(
        &self,
        apply: impl AsyncFn(&mut ClientSession) -> Result<T, ApplyError>,
        confirm: impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
    ) -> Result<T, SandboxStoreError> {
        self.retirement_transaction_attempts(RetirementTransactionStart::Runner, apply, confirm)
            .await
    }

    pub(in crate::store::native_retirement_action) async fn retirement_transaction_attempts<T, E>(
        &self,
        start: RetirementTransactionStart,
        apply: impl AsyncFn(&mut ClientSession) -> Result<T, E>,
        confirm: impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
    ) -> Result<T, SandboxStoreError>
    where
        E: Into<RetirementAttemptError>,
    {
        let mut tx = self.client.start_session().await.map_err(unavailable)?;
        for attempt in 0..RETIRE_TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                let jitter = uuid::Uuid::new_v4().as_u128() as u64;
                let delay = match attempt {
                    1 => std::time::Duration::from_micros(500 + (jitter % 1_000)),
                    2 => std::time::Duration::from_micros(1_000 + (jitter % 2_000)),
                    3 => std::time::Duration::from_micros(2_000 + (jitter % 3_000)),
                    4 => std::time::Duration::from_micros(3_000 + (jitter % 4_000)),
                    5 => std::time::Duration::from_micros(5_000 + (jitter % 5_000)),
                    _ => crate::store::contention::delay(attempt - 3, jitter),
                };
                tokio::time::sleep(delay).await;
            }
            if matches!(start, RetirementTransactionStart::Runner) {
                start_transaction(&mut tx).await.map_err(unavailable)?;
            }
            let result = match apply(&mut tx).await.map_err(Into::into) {
                Ok(result) => result,
                // The starter owns cleanup for a failed snapshot barrier.
                Err(RetirementAttemptError::Start(error)) => return Err(unavailable(error)),
                Err(RetirementAttemptError::Body(error)) => {
                    let aborted = tx.abort_guarded().await;
                    match error {
                        ApplyError::Driver(error)
                            if retryable_body_error(&error)
                                && attempt + 1 < RETIRE_TRANSACTION_ATTEMPTS =>
                        {
                            aborted.map_err(unavailable)?;
                            continue;
                        }
                        ApplyError::Driver(error) => {
                            let original = error
                                .get_custom::<super::OutboxIdentityCollision>()
                                .map(|collision| &collision.0)
                                .or_else(|| {
                                    error
                                        .get_custom::<super::OperationClaimCollision>()
                                        .map(|collision| &collision.0)
                                })
                                .unwrap_or(&error);
                            return Err(unavailable(original));
                        }
                        ApplyError::Domain(error) => return Err(error),
                    }
                }
            };
            match commit_transaction(&mut tx).await {
                CommitOutcome::Committed => return Ok(result),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(error) => {
                    return confirm(result).await?.ok_or_else(|| unavailable(error));
                }
                CommitOutcome::Failed(error) => return Err(unavailable(error)),
            }
        }
        Err(SandboxStoreError::Unavailable(
            "retirement commit could not be confirmed".into(),
        ))
    }
}
