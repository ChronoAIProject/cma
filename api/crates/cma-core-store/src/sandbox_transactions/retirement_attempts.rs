//! Bounded attempts of one Sandbox retirement transaction.
use std::time::Duration;

use cma_kit_mongo::{retry::contention_delay, transactions::is_transient};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{error::Error, ClientSession};

use futures_util::future::BoxFuture;

use super::ApplyError;
use crate::operation_claims::folded_retirement::OperationClaimCollision;
use crate::transaction_terminal::publication::{commit_transaction, start_transaction};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::CoreStore;

pub mod rules;
pub use rules::RetirementTransactionStart;
use rules::{
    retirement_attempt, retirement_body_retries, retirement_commit_step, retirement_confirmation,
    retirement_failure_step, retirement_pause, RetirementAttempt, RetirementCommit,
    RetirementFailure, RetirementFailureStep, RetirementPause,
};

pub enum RetirementAttemptError {
    Start(Error),
    Body(ApplyError),
}

/// One attempt. It borrows the session and the context of its runner. A boxed future keeps the proof
/// that it can move between threads, which the compiler loses for a generic async closure.
pub type AttemptFuture<'a, T, E = RetirementAttemptError> = BoxFuture<'a, Result<T, E>>;

impl From<ApplyError> for RetirementAttemptError {
    // formal: no decision — Keep the error of the transaction body as it is.
    fn from(error: ApplyError) -> Self {
        Self::Body(error)
    }
}

/// Another writer already stored this outbox identity.
#[derive(Debug)]
pub struct OutboxIdentityCollision(pub Error);

/// Whether a failed transaction body may run again. Its commit was never sent.
// formal: core — Accept a transient label or one of the two identity markers. | MongoDB driver | The driver holds the labels and the marker of its custom error. | sandbox_transactions::retirement_attempts::rules::retirement_body_retries
pub fn retryable_body_error(error: &Error) -> bool {
    retirement_body_retries(
        is_transient(error),
        error.get_custom::<OutboxIdentityCollision>().is_some(),
        error.get_custom::<OperationClaimCollision>().is_some(),
    )
}

enum AttemptStep<T> {
    Finished(Result<T, SandboxStoreError>),
    Again,
}

impl CoreStore {
    // formal: core — Start every attempt here and leave all bounds to the shared runner. | sandbox_transactions::retirement_attempts::rules::retirement_attempt
    pub async fn retirement_transaction<C, T>(
        &self,
        context: &C,
        apply: impl for<'a> Fn(&'a mut ClientSession, &'a C) -> AttemptFuture<'a, T, ApplyError>,
        confirm: impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
    ) -> Result<T, SandboxStoreError> {
        self.retirement_transaction_attempts(
            RetirementTransactionStart::Runner,
            context,
            apply,
            confirm,
        )
        .await
    }

    // formal: core — Run the attempts on one session until one finishes, and report an unconfirmed commit after the last one. | MongoDB driver, tokio time and UUID | A finished attempt is returned as it is. A session or transaction that cannot start is unavailable. | sandbox_transactions::retirement_attempts::rules::retirement_attempt
    pub async fn retirement_transaction_attempts<C, T, E>(
        &self,
        start: RetirementTransactionStart,
        context: &C,
        apply: impl for<'a> Fn(&'a mut ClientSession, &'a C) -> AttemptFuture<'a, T, E>,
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
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut attempt = 0;
        while let RetirementAttempt::Run { pause, begin } = retirement_attempt(attempt, start) {
            if pause {
                let seed = uuid::Uuid::new_v4().as_u128() as u64;
                tokio::time::sleep(pause_duration(attempt, seed)).await;
            }
            if begin {
                start_transaction(&mut tx)
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            }
            let step = match apply(&mut tx, context).await {
                Ok(sealed) => settle_commit(&mut tx, sealed, &confirm).await,
                Err(error) => settle_failure(&mut tx, error.into(), attempt).await,
            };
            if let AttemptStep::Finished(result) = step {
                return result;
            }
            attempt += 1;
        }
        Err(SandboxStoreError::Unavailable(
            "retirement commit could not be confirmed".into(),
        ))
    }
}

// formal: core — Use the short jittered pause first and the shared contention pause later. | Duration | The kit proves the shared pause. | sandbox_transactions::retirement_attempts::rules::retirement_pause
fn pause_duration(attempt: usize, seed: u64) -> Duration {
    match retirement_pause(attempt, seed) {
        RetirementPause::Micros(micros) => Duration::from_micros(micros),
        RetirementPause::Contention(step) => contention_delay(step, seed),
    }
}

// formal: core — Commit the applied body and act on the resolved commit. | MongoDB driver | An unknown commit is judged by its durable confirmation. | sandbox_transactions::retirement_attempts::rules::retirement_commit_step
async fn settle_commit<T>(
    tx: &mut ClientSession,
    sealed: T,
    confirm: &impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
) -> AttemptStep<T> {
    match retirement_commit_step(commit_transaction(tx).await, sealed) {
        RetirementCommit::Sealed(sealed) => AttemptStep::Finished(Ok(sealed)),
        RetirementCommit::Again => AttemptStep::Again,
        RetirementCommit::Confirm(sealed, error) => {
            AttemptStep::Finished(confirm_commit(sealed, error, confirm).await)
        }
        RetirementCommit::Unavailable(error) => {
            AttemptStep::Finished(Err(SandboxStoreError::Unavailable(error.to_string())))
        }
    }
}

// formal: core — Accept an unknown commit only when the durable record confirms it. | caller's confirmation read | An unconfirmed commit keeps the driver's text. | sandbox_transactions::retirement_attempts::rules::retirement_confirmation
async fn confirm_commit<T>(
    sealed: T,
    error: Error,
    confirm: &impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
) -> Result<T, SandboxStoreError> {
    let observed = confirm(sealed).await;
    retirement_confirmation(observed, SandboxStoreError::Unavailable(error.to_string()))
}

// formal: core — Abort a failed body and decide whether it runs again. | MongoDB driver | The commit of a failed body was never sent. The driver hides an error of the server in its abort call, so the call does not confirm the abort. The starter owns the cleanup of a failed start. The text of an identity collision is the driver's original one. | sandbox_transactions::retirement_attempts::rules::retirement_failure_step
async fn settle_failure<T>(
    tx: &mut ClientSession,
    error: RetirementAttemptError,
    attempt: usize,
) -> AttemptStep<T> {
    let unavailable = |error: &Error| SandboxStoreError::Unavailable(error.to_string());
    let failure = match error {
        RetirementAttemptError::Start(error) => RetirementFailure::Start(unavailable(&error)),
        RetirementAttemptError::Body(error) => {
            let aborted = tx.abort_guarded().await;
            match error {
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
                    RetirementFailure::Driver {
                        error: unavailable(original),
                        retryable: retryable_body_error(&error),
                        aborted: aborted.map_err(|abort| unavailable(&abort)),
                    }
                }
                ApplyError::Domain(error) => RetirementFailure::Domain(error),
            }
        }
    };
    match retirement_failure_step(failure, attempt) {
        RetirementFailureStep::Again => AttemptStep::Again,
        RetirementFailureStep::Refused(error) => AttemptStep::Finished(Err(error)),
    }
}
