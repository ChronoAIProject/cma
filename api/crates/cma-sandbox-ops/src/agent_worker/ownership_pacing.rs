//! Apply ownership pacing to the original Agent observation and coordinator.

use std::{future::Future, time::Duration};

use layer2_core::{
    agent_ownership::{OwnershipError, STORE_DEADLINE_MS},
    sandbox::{store::SandboxStoreError, Agent},
};

use crate::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin};

use super::ownership_pacing_rules::{
    allows_background_ownership_delay, ownership_finish_plan, OwnershipFinishPlan,
};

// formal: blocked — Read the original Agent before detaching, and poll only the selected handoff. | Store and coordinator futures | ownership_finish_plan | ownership_pacing::handoff_preserves_work_and_background_finality
pub async fn finish_ownership_attempt<Foreground, Background>(
    agent: impl Future<Output = Result<Option<Agent>, SandboxStoreError>>,
    detach: impl FnOnce(),
    foreground: impl FnOnce() -> Foreground,
    background: impl FnOnce() -> Background,
    attempt: &LifecycleAttempt,
) -> Result<(), LifecycleTaskFailure>
where
    Foreground: Future<Output = Result<(), OwnershipError>>,
    Background: Future<Output = Result<(), OwnershipError>>,
{
    let agent = agent
        .await
        .map_err(|error| attempt.store(Origin::PostWorkRead, error))?;
    let Some(plan) = ownership_finish_plan(agent.as_ref().map(|row| row.status)) else {
        return Ok(());
    };
    detach();
    match plan {
        OwnershipFinishPlan::DetachThenHandoff => foreground().await,
        OwnershipFinishPlan::DetachThenBackgroundHandoff => background().await,
    }
    .map_err(|error| attempt.ownership(Origin::Handoff, error))
}

// formal: blocked — Poll the Agent read with the original deadline only after background cleanup has been deferred. | Store and Tokio timeout | allows_background_ownership_delay | ownership_pacing::defer_only_background_work_without_control_intent
pub async fn defer_ownership_retry<Read>(
    cleanup_deferred: impl Future<Output = bool>,
    agent: impl FnOnce() -> Read,
) -> bool
where
    Read: Future<Output = Result<Option<Agent>, SandboxStoreError>>,
{
    if !cleanup_deferred.await {
        return false;
    }
    let agent = match tokio::time::timeout(Duration::from_millis(STORE_DEADLINE_MS), agent()).await
    {
        Ok(Ok(agent)) => agent,
        Ok(Err(_)) | Err(_) => {
            tracing::debug!(
                "Ownership pacing observation unavailable; retain ordinary lifecycle admission"
            );
            return false;
        }
    };
    allows_background_ownership_delay(agent.as_ref().map(|row| {
        (
            row.status,
            row.requested_stop_reason.is_some(),
            row.deleted_at.is_some(),
        )
    }))
}
