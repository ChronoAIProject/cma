use super::*;

pub(in crate::store::native_retirement_action) enum RetirementTransactionStart {
    Runner,
    CallerScope,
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

    pub(in crate::store::native_retirement_action) async fn retirement_transaction_attempts<T>(
        &self,
        start: RetirementTransactionStart,
        apply: impl AsyncFn(&mut ClientSession) -> Result<T, ApplyError>,
        confirm: impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
    ) -> Result<T, SandboxStoreError> {
        let mut tx = self.client.start_session().await.map_err(unavailable)?;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            if matches!(start, RetirementTransactionStart::Runner) {
                start_transaction(&mut tx).await.map_err(unavailable)?;
            }
            let result = match apply(&mut tx).await {
                Ok(result) => result,
                Err(error) => {
                    let aborted = tx.abort_guarded().await;
                    match error {
                        ApplyError::Driver(error)
                            if retryable_body_error(&error)
                                && attempt + 1 < TRANSACTION_ATTEMPTS =>
                        {
                            aborted.map_err(unavailable)?;
                            continue;
                        }
                        ApplyError::Driver(error) => {
                            let original = error
                                .get_custom::<super::OutboxIdentityCollision>()
                                .map_or(&error, |collision| &collision.0);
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
