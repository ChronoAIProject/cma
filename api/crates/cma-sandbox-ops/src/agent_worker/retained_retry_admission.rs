//! Admit the same retained retry before a reconnect can claim its inspection park.

use std::future::Future;
use std::time::SystemTime;

use layer2_core::sandbox::store::SandboxStoreError;

use super::retained_parent_rules::{
    retained_parent_defers_reconnect, retained_retry_due, RetainedRetryRead,
};

pub trait RetainedRetryAdmissionPort: Sync {
    type Retry: Send + Sync;

    fn admit(
        &self,
        now: SystemTime,
    ) -> impl Future<Output = Result<RetainedRetryRead<Self::Retry>, SandboxStoreError>> + Send;
    fn parents_ready(&self, retry: &Self::Retry) -> bool;
    fn owner_is_current(&self) -> bool;
    fn record_parent_refusal(
        &self,
        retry: &Self::Retry,
        at: SystemTime,
    ) -> impl Future<Output = Result<(), SandboxStoreError>> + Send;
    fn claim(
        &self,
        retry: Self::Retry,
    ) -> impl Future<Output = Result<RetainedRetryRead<Self::Retry>, SandboxStoreError>> + Send;
}

// formal: blocked — Read the same due retry, write a live parent's deferral when selected, and claim only an admitted inspection. | Store, owner clock and monotonic elapsed time | retained_parent_defers_reconnect, retained_retry_due | retained_connection::retained_retry_keeps_parent_refusal_before_the_claim
pub async fn admit_retained_retry<P: RetainedRetryAdmissionPort>(
    port: &P,
    pacing: bool,
    now: SystemTime,
    elapsed: impl FnOnce() -> std::time::Duration,
) -> Result<Option<P::Retry>, SandboxStoreError> {
    let Some(retry) = retained_retry_due(port.admit(now).await?) else {
        return Ok(None);
    };
    if retained_parent_defers_reconnect(pacing, port.parents_ready(&retry)) {
        if port.owner_is_current() {
            port.record_parent_refusal(&retry, now + elapsed()).await?;
        }
        return Ok(None);
    }
    Ok(retained_retry_due(port.claim(retry).await?))
}
