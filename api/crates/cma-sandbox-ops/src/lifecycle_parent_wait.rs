//! Drive the original Agent parent readiness wait around authenticated observations.

use std::time::Duration;

use layer2_core::WorkspaceId;
use tokio::{sync::Notify, time::Instant};

use crate::{
    agent_lifecycle_readiness::Observation,
    lifecycle_parent_progress::{
        lifecycle_claim_wait, lifecycle_parent_progress, parent_claim_route, parent_final_route,
        ParentClaimObservation, ParentClaimRoute, ParentFinalObservation, ParentFinalRoute,
        ParentProgress,
    },
    lifecycle_readiness_rules::lifecycle_readiness_delay,
};

#[async_trait::async_trait]
pub trait ParentReadinessPort: Sync {
    type Error: Send;

    async fn budget(&self) -> Result<Duration, Self::Error>;
    fn readiness_signal(&self) -> Option<&Notify>;
    async fn observe(&self) -> Result<Observation, Self::Error>;
    async fn ready_workspace(
        &self,
        observation: Observation,
    ) -> Result<Option<WorkspaceId>, Self::Error>;
    async fn report_sandbox_ready(&self) -> Result<(), Self::Error>;
    async fn report_key_ready(&self) -> Result<(), Self::Error>;
    fn is_unavailable(&self, error: &Self::Error) -> bool;
    fn unavailable(&self) -> Self::Error;
    fn readiness_timeout(&self) -> Self::Error;
}

// formal: blocked — Sample the clock before the original durable budget, subscribe before each authenticated observation, and retain the exact claim and final outcomes. | Store, clock, Notify, reporting callbacks | lifecycle_claim_wait, lifecycle_parent_progress, lifecycle_readiness_delay, parent_claim_route, parent_final_route | lifecycle_readiness::parent_wait_keeps_original_budget_and_signal_order
pub async fn wait_for_parent_workspace<P: ParentReadinessPort>(
    port: &P,
) -> Result<WorkspaceId, P::Error> {
    let started = Instant::now();
    let remaining = port.budget().await?;
    let deadline = started + remaining;
    if !remaining.is_zero() {
        let claim_deadline =
            started + Duration::from_nanos(lifecycle_claim_wait(remaining.as_nanos()) as u64);
        let outcome = tokio::time::timeout_at(claim_deadline, async {
            let mut reported = ParentProgress::default();
            let fallback = Notify::new();
            let readiness = port.readiness_signal().unwrap_or(&fallback);
            loop {
                // The notification has no authority. Install it before the read.
                let changed = readiness.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                let observation = port.observe().await?;
                let progress = lifecycle_parent_progress(
                    reported,
                    observation.sandbox.status,
                    observation.sandbox.runtime.is_some(),
                    observation.sandbox.credential.delivered,
                );
                if progress.sandbox {
                    port.report_sandbox_ready().await?;
                    reported.sandbox = true;
                }
                if progress.credential {
                    port.report_key_ready().await?;
                    reported.credential = true;
                }
                if let Some(id) = port.ready_workspace(observation).await? {
                    return Ok(id);
                }
                let delay =
                    Duration::from_millis(lifecycle_readiness_delay(started.elapsed().as_secs()));
                tokio::select! {
                    _ = &mut changed => {},
                    _ = tokio::time::sleep(delay) => {},
                }
            }
        })
        .await;
        let observation = match outcome {
            Ok(Ok(id)) => ParentClaimObservation::Ready(id),
            Ok(Err(error)) if port.is_unavailable(&error) => {
                ParentClaimObservation::TemporarilyUnavailable(error)
            }
            Ok(Err(error)) => ParentClaimObservation::Refused(error),
            Err(_) => ParentClaimObservation::TimedOut,
        };
        let expired = match &observation {
            ParentClaimObservation::TemporarilyUnavailable(_)
            | ParentClaimObservation::TimedOut => Instant::now() >= deadline,
            _ => false,
        };
        match parent_claim_route(observation, expired) {
            ParentClaimRoute::Ready(id) => return Ok(id),
            ParentClaimRoute::Propagate(error) => return Err(error),
            ParentClaimRoute::RetryAfterClaim => {}
            ParentClaimRoute::Unavailable => return Err(port.unavailable()),
        }
    }
    let final_read = tokio::time::timeout(Duration::from_secs(2), async {
        let observation = port.observe().await?;
        port.ready_workspace(observation).await
    })
    .await;
    let observation = match final_read {
        Ok(Ok(Some(id))) => ParentFinalObservation::Ready(id),
        Ok(Ok(None)) => ParentFinalObservation::Pending,
        Ok(Err(error)) if port.is_unavailable(&error) => {
            ParentFinalObservation::TemporarilyUnavailable
        }
        Ok(Err(error)) => ParentFinalObservation::Refused(error),
        Err(_) => ParentFinalObservation::TimedOut,
    };
    match parent_final_route(observation) {
        ParentFinalRoute::Ready(id) => {
            port.report_sandbox_ready().await?;
            port.report_key_ready().await?;
            Ok(id)
        }
        ParentFinalRoute::Propagate(error) => Err(error),
        ParentFinalRoute::ReadinessTimeout => Err(port.readiness_timeout()),
    }
}
