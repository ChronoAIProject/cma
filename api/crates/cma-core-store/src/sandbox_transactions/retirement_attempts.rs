//! Bounded attempts of one Sandbox retirement transaction.
use std::time::Duration;

use cma_kit_mongo::{retry::contention_delay, transactions::is_transient};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{error::Error, ClientSession};

use super::ApplyError;
use crate::operation_claims::folded_retirement::OperationClaimCollision;
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::CoreStore;

/// Concurrent same-owner retirements contend on `allocation_buckets`. Match
/// admission retry headroom with tight low-millisecond initial backoff so
/// bursts of 7-10 concurrent DELETEs resolve without 503s.
const RETIRE_TRANSACTION_ATTEMPTS: usize = 16;

pub enum RetirementTransactionStart {
    Runner,
    CallerScope,
}

pub enum RetirementAttemptError {
    Start(Error),
    Body(ApplyError),
}

impl From<ApplyError> for RetirementAttemptError {
    fn from(error: ApplyError) -> Self {
        Self::Body(error)
    }
}

/// Another writer already stored this outbox identity.
#[derive(Debug)]
pub struct OutboxIdentityCollision(pub Error);

pub fn retryable_body_error(error: &Error) -> bool {
    is_transient(error)
        || error.get_custom::<OutboxIdentityCollision>().is_some()
        || error.get_custom::<OperationClaimCollision>().is_some()
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl CoreStore {
    pub async fn retirement_transaction<T>(
        &self,
        apply: impl AsyncFn(&mut ClientSession) -> Result<T, ApplyError>,
        confirm: impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
    ) -> Result<T, SandboxStoreError> {
        self.retirement_transaction_attempts(RetirementTransactionStart::Runner, apply, confirm)
            .await
    }

    pub async fn retirement_transaction_attempts<T, E>(
        &self,
        start: RetirementTransactionStart,
        apply: impl AsyncFn(&mut ClientSession) -> Result<T, E>,
        confirm: impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
    ) -> Result<T, SandboxStoreError>
    where
        E: Into<RetirementAttemptError>,
    {
        let mut tx = self
            .sandboxes()
            .client()
            .start_session()
            .await
            .map_err(unavailable)?;
        for attempt in 0..RETIRE_TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                let jitter = uuid::Uuid::new_v4().as_u128() as u64;
                let delay = match attempt {
                    1 => Duration::from_micros(500 + (jitter % 1_000)),
                    2 => Duration::from_micros(1_000 + (jitter % 2_000)),
                    3 => Duration::from_micros(2_000 + (jitter % 3_000)),
                    4 => Duration::from_micros(3_000 + (jitter % 4_000)),
                    5 => Duration::from_micros(5_000 + (jitter % 5_000)),
                    _ => contention_delay(attempt - 3, jitter),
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
                                .get_custom::<OutboxIdentityCollision>()
                                .map(|collision| &collision.0)
                                .or_else(|| {
                                    error
                                        .get_custom::<OperationClaimCollision>()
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
