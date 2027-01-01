//! Wait on the original authenticated Agent observation.

use std::{future::Future, time::Duration};

use cma_sandbox_domain::status::AgentStatus;
use tokio::time::Instant;

use crate::{
    lifecycle_readiness_rules::lifecycle_readiness_delay,
    lifecycle_worker_claim_rules::{worker_agent_readiness, WorkerAgentReadiness},
};

#[derive(Debug, PartialEq, Eq)]
pub enum WorkerReadyError<E> {
    Refused(E),
    PreparationFailed,
    TimedOut,
}

// formal: blocked — Poll only the original Agent at the existing cadence and deadline. | Tokio clock and authenticated Agent callback | worker_agent_readiness, lifecycle_readiness_delay | lifecycle_readiness::worker_ready_wait_preserves_failure_timeout_and_original_status
pub async fn wait_for_worker_agent<E, Read>(
    mut read: impl FnMut() -> Read,
) -> Result<(), WorkerReadyError<E>>
where
    Read: Future<Output = Result<AgentStatus, E>>,
{
    tokio::time::timeout(Duration::from_secs(180), async {
        let started = Instant::now();
        loop {
            let status = read().await.map_err(WorkerReadyError::Refused)?;
            match worker_agent_readiness(status) {
                WorkerAgentReadiness::Ready => return Ok(()),
                WorkerAgentReadiness::Failed => return Err(WorkerReadyError::PreparationFailed),
                WorkerAgentReadiness::Wait => {
                    let delay = lifecycle_readiness_delay(started.elapsed().as_secs());
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
            }
        }
    })
    .await
    .map_err(|_| WorkerReadyError::TimedOut)?
}
