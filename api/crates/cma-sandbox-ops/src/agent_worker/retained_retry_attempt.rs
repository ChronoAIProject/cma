//! Coordinate one retained connection attempt with its original Store observation.

use std::{future::Future, time::SystemTime};

use layer2_core::sandbox::store::SandboxStoreError;

use super::{
    retained_retry_admission::{admit_retained_retry, RetainedRetryAdmissionPort},
    retained_retry_outcome_rules::{
        retained_retry_outcome, RetainedRetryFailure, RetainedRetryOutcome,
    },
};

pub trait RetainedRetryAttemptPort: RetainedRetryAdmissionPort {
    type AttachmentError: Into<SandboxStoreError> + Send;

    fn attach<'a>(
        &'a self,
        retry: Self::Retry,
    ) -> impl Future<Output = (&'a Self::Retry, Result<bool, Self::AttachmentError>)> + Send;

    fn settle(
        &self,
        retry: &Self::Retry,
        installed: bool,
    ) -> impl Future<Output = Result<bool, SandboxStoreError>> + Send;

    fn observe_failure(
        &self,
        error: Self::AttachmentError,
    ) -> RetainedRetryFailure<Self::AttachmentError>;

    fn record_runtime_refusal(
        &self,
        retry: &Self::Retry,
        at: SystemTime,
    ) -> impl Future<Output = Result<(), SandboxStoreError>> + Send;
}

// formal: blocked — Sample the original clocks before admission, bind its claimed observation and carry the first refusal or successful attachment into the exact following effect. | Store futures, Tokio and wall clocks, provider futures | retained_parent_defers_reconnect, retained_retry_due, retained_retry_outcome, retained_park_retirement_plan | retained_connection::retained_retry_attempt_keeps_the_claimed_observation
pub async fn run_retained_retry_attempt(
    port: &impl RetainedRetryAttemptPort,
    parent_pacing: bool,
) -> Result<bool, SandboxStoreError> {
    let started = tokio::time::Instant::now();
    let now = SystemTime::now();
    let Some(retry) = admit_retained_retry(port, parent_pacing, now, || started.elapsed()).await?
    else {
        return Ok(false);
    };
    let (retry, result) = port.attach(retry).await;
    match result {
        Ok(installed) => port.settle(retry, installed).await,
        Err(error) => match retained_retry_outcome(port.observe_failure(error)) {
            RetainedRetryOutcome::Skip => Ok(false),
            RetainedRetryOutcome::RecordRuntimeUnavailable => {
                port.record_runtime_refusal(retry, now + started.elapsed())
                    .await?;
                Ok(false)
            }
            RetainedRetryOutcome::Propagate(error) => Err(error.into()),
        },
    }
}
