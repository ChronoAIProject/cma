use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::trigger_domain::{
    Launch, LaunchBlockedReason, LaunchRequirementRefresh, LaunchState, ResolvedResource,
    ServiceRequirementState,
};

use crate::rules::{
    BoundaryAction, LaunchBlock, SandboxWaitAction, boundary_action, sandbox_wait_action,
};

use super::driver::LaunchResourceError;
use super::support::domain_error;
use super::{LaunchWorker, LaunchWorkerError};

impl LaunchWorker {
    pub(super) async fn prepare_boundary(
        &self,
        launch: Launch,
        now: SystemTime,
    ) -> Result<Option<Launch>, LaunchWorkerError> {
        if launch.state == LaunchState::Ready {
            return Ok(Some(launch));
        }
        let paused = match self.resources.orchestration_paused().await {
            Ok(paused) => paused,
            Err(failure) => {
                self.handle_control_failure(launch, failure, now).await?;
                return Ok(None);
            }
        };
        let blocked = match launch.blocked_reason.as_ref() {
            None => LaunchBlock::None,
            Some(LaunchBlockedReason::OrchestrationPaused) => LaunchBlock::Paused,
            Some(LaunchBlockedReason::ConnectionRequired { .. }) => LaunchBlock::Connection,
            Some(LaunchBlockedReason::SandboxPausedReviving) => LaunchBlock::Reviving,
            Some(LaunchBlockedReason::RecoveryRequired) => LaunchBlock::Recovery,
        };
        match boundary_action(paused, blocked) {
            BoundaryAction::Continue => Ok(Some(launch)),
            BoundaryAction::BlockPaused => {
                self.block(launch, LaunchBlockedReason::OrchestrationPaused, None, now)
                    .await?;
                Ok(None)
            }
            BoundaryAction::ResumePaused => self
                .resume(launch, LaunchBlockedReason::OrchestrationPaused, None, now)
                .await
                .map(Some),
            BoundaryAction::RefreshConnection => {
                let Some(LaunchBlockedReason::ConnectionRequired { service }) =
                    launch.blocked_reason.clone()
                else {
                    unreachable!("a connection refresh requires a recorded service");
                };
                self.refresh_connection_block(launch, service, now).await
            }
            BoundaryAction::ReadReviving => self.refresh_reviving_block(launch, blocked, now).await,
            BoundaryAction::RefuseRecovery => Err(LaunchWorkerError::Corrupt(
                "non-wakeable recovery Launch was claimed".into(),
            )),
        }
    }

    async fn refresh_connection_block(
        &self,
        launch: Launch,
        service: layer2_core::ServiceId,
        now: SystemTime,
    ) -> Result<Option<Launch>, LaunchWorkerError> {
        let state = match self
            .resources
            .requirements(&launch.owner, std::slice::from_ref(&service))
            .await
        {
            Ok(requirements) if matches!(requirements.as_slice(), [requirement] if requirement.service == service) => {
                requirements[0].state
            }
            Ok(_) => {
                tracing::error!(
                    launch_id = %launch.id,
                    service = %service,
                    "service requirement refresh crossed its requested boundary"
                );
                ServiceRequirementState::Unknown
            }
            Err(error) => {
                tracing::warn!(
                    launch_id = %launch.id,
                    service = %service,
                    error = %error,
                    "service requirement refresh failed"
                );
                ServiceRequirementState::Unknown
            }
        };
        let refresh = Some(LaunchRequirementRefresh {
            service: service.clone(),
            state,
            checked_at: rfc3339_at(now),
        });
        let reason = LaunchBlockedReason::ConnectionRequired { service };
        if state == ServiceRequirementState::Satisfied {
            self.resume(launch, reason, refresh, now).await.map(Some)
        } else {
            self.block(launch, reason, refresh, now).await?;
            Ok(None)
        }
    }

    // formal: blocked — the async LaunchResourceDriver supplies the Sandbox observation. sandbox_wait_action checks its identity, owner and status. | reused_paused_sandbox_reblocks_until_revive_becomes_active
    async fn refresh_reviving_block(
        &self,
        launch: Launch,
        blocked: LaunchBlock,
        now: SystemTime,
    ) -> Result<Option<Launch>, LaunchWorkerError> {
        let sandbox_id = match &launch.resolution.sandbox {
            ResolvedResource::Reused(id) | ResolvedResource::Created(id) => id,
            ResolvedResource::Pending => {
                return Err(LaunchWorkerError::Corrupt(
                    "reviving Launch has no resolved Sandbox".into(),
                ));
            }
        };
        let observed = match self.resources.sandbox(sandbox_id).await {
            Ok(sandbox) => sandbox,
            Err(error) => {
                tracing::warn!(launch_id = %launch.id, error = %error, "reviving Sandbox read failed");
                None
            }
        };
        let action = sandbox_wait_action(
            blocked,
            sandbox_id.as_str(),
            launch.owner.as_str(),
            observed.as_ref().map(|sandbox| {
                (
                    sandbox.id.as_str(),
                    sandbox.owner.as_str(),
                    sandbox.status.as_str(),
                )
            }),
        );
        match action {
            SandboxWaitAction::Resume => self
                .resume(
                    launch,
                    LaunchBlockedReason::SandboxPausedReviving,
                    None,
                    now,
                )
                .await
                .map(Some),
            SandboxWaitAction::Defer => {
                let mut launch = launch;
                let expected = launch.revision;
                let fence = self.fence(&launch)?;
                let at = rfc3339_at(now);
                launch
                    .defer_worker_sandbox_wait(
                        &self.config.holder,
                        fence,
                        rfc3339_at(now + self.config.poll_delay),
                        at.clone(),
                    )
                    .map_err(domain_error)?;
                self.commit(expected, launch, at, Vec::new()).await?;
                Ok(None)
            }
            SandboxWaitAction::RecordBlock => {
                self.block(
                    launch,
                    LaunchBlockedReason::SandboxPausedReviving,
                    None,
                    now,
                )
                .await?;
                Ok(None)
            }
        }
    }

    async fn handle_control_failure(
        &self,
        launch: Launch,
        failure: LaunchResourceError,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let Some(reason) = launch.blocked_reason.clone() else {
            return self.settle_resource_failure(launch, failure, now).await;
        };
        let refresh = match &reason {
            LaunchBlockedReason::ConnectionRequired { service } => Some(LaunchRequirementRefresh {
                service: service.clone(),
                state: ServiceRequirementState::Unknown,
                checked_at: rfc3339_at(now),
            }),
            _ => None,
        };
        tracing::warn!(launch_id = %launch.id, error = %failure, "Launch control refresh failed");
        self.block(launch, reason, refresh, now).await.map(|_| ())
    }

    pub(super) async fn block(
        &self,
        mut launch: Launch,
        reason: LaunchBlockedReason,
        refresh: Option<LaunchRequirementRefresh>,
        now: SystemTime,
    ) -> Result<Launch, LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .block_worker_launch(
                &self.config.holder,
                fence,
                reason,
                refresh,
                rfc3339_at(now + self.config.poll_delay),
                at.clone(),
            )
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await
    }

    async fn resume(
        &self,
        mut launch: Launch,
        reason: LaunchBlockedReason,
        refresh: Option<LaunchRequirementRefresh>,
        now: SystemTime,
    ) -> Result<Launch, LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .resume_worker_launch(&self.config.holder, fence, reason, refresh, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await
    }
}
