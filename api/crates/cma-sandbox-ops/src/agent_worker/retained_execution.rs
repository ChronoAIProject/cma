//! Settle retained connection work after its exact authority stops.

use std::{future::Future, sync::Arc};

use layer2_core::{agent_ownership::Authority, sandbox::store::SandboxStoreError};

#[derive(Debug, PartialEq, Eq)]
pub enum RetainedRun<T> {
    Completed(T),
    Parked,
}

// formal: blocked — Return completed work directly and poll the park write only after the original receiver cancellation ends authority execution. | Authority task-local execution and Store future | First authority refusal and lazy park write | retained_connection::retained_execution_parks_only_the_cancelled_receiver
pub async fn run_parking_retained<T>(
    authority: &Arc<Authority>,
    work: impl Future<Output = Result<T, SandboxStoreError>>,
    park: impl Future<Output = Result<bool, SandboxStoreError>>,
) -> Result<RetainedRun<T>, SandboxStoreError> {
    match authority.run(work).await {
        Ok(result) => result.map(RetainedRun::Completed),
        Err(_) => {
            if !authority.receiver_cancelled() {
                return Err(SandboxStoreError::Conflict);
            }
            if park.await? {
                return Ok(RetainedRun::Parked);
            }
            Err(SandboxStoreError::Conflict)
        }
    }
}
