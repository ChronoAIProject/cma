use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::trigger_domain::{
    Launch, LaunchBlockedReason, LaunchRequirementRefresh, ServiceRequirementState,
};

use crate::rules::{
    boundary_action, worker_assigned_resource, worker_control_failure,
    worker_reviving_sandbox_can_resume, worker_should_read_pause_state, BoundaryAction,
    ControlReadFailure, LaunchBlock, RetainedControlBlock, WorkerServiceRepair,
};

use super::driver::LaunchResourceError;
use super::support::{
    domain_error, launch_state_observation, resource_assignment, service_requirement_observation,
};
use super::{LaunchWorker, LaunchWorkerError};

impl LaunchWorker {
    // formal: core — Skip the pause read only for Ready monitoring, then apply the existing pause and block rules. | rules::worker_should_read_pause_state
    pub(super) async fn prepare_boundary(
        &self,
        launch: Launch,
        now: SystemTime,
    ) -> Result<Option<Launch>, LaunchWorkerError> {
        if !worker_should_read_pause_state(launch_state_observation!(launch.state)) {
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
            BoundaryAction::ReadReviving => self.refresh_reviving_block(launch, now).await,
            BoundaryAction::RefuseRecovery => Err(LaunchWorkerError::Corrupt(
                "non-wakeable recovery Launch was claimed".into(),
            )),
        }
    }

    // formal: core — Use only one matching service observation before resuming or reblocking the Launch. | rules::worker_service_repair_observation
    async fn refresh_connection_block(
        &self,
        launch: Launch,
        service: layer2_core::ServiceId,
        now: SystemTime,
    ) -> Result<Option<Launch>, LaunchWorkerError> {
        let observed = match self
            .resources
            .requirements(&launch.owner, std::slice::from_ref(&service))
            .await
        {
            Ok(requirements) => {
                let observed = service_requirement_observation(service.as_str(), &requirements);
                if matches!(observed, WorkerServiceRepair::Block(None)) {
                    tracing::error!(
                        launch_id = %launch.id,
                        service = %service,
                        "service requirement refresh crossed its requested boundary"
                    );
                }
                observed
            }
            Err(error) => {
                tracing::warn!(
                    launch_id = %launch.id,
                    service = %service,
                    error = %error,
                    "service requirement refresh failed"
                );
                WorkerServiceRepair::Block(None)
            }
        };
        let (resume, state) = match observed {
            WorkerServiceRepair::Repair => (true, ServiceRequirementState::Satisfied),
            WorkerServiceRepair::Block(state) => {
                (false, state.unwrap_or(ServiceRequirementState::Unknown))
            }
        };
        let refresh = Some(LaunchRequirementRefresh {
            service: service.clone(),
            state,
            checked_at: rfc3339_at(now),
        });
        let reason = LaunchBlockedReason::ConnectionRequired { service };
        if resume {
            self.resume(launch, reason, refresh, now).await.map(Some)
        } else {
            self.block(launch, reason, refresh, now).await?;
            Ok(None)
        }
    }

    // formal: core — Read the assigned Sandbox and resume only on the exact owner, ID and settled status. | rules::worker_reviving_sandbox_can_resume
    async fn refresh_reviving_block(
        &self,
        launch: Launch,
        now: SystemTime,
    ) -> Result<Option<Launch>, LaunchWorkerError> {
        let Some((sandbox_id, _)) =
            worker_assigned_resource(resource_assignment!(&launch.resolution.sandbox))
        else {
            return Err(LaunchWorkerError::Corrupt(
                "reviving Launch has no resolved Sandbox".into(),
            ));
        };
        let observed = match self.resources.sandbox(sandbox_id).await {
            Ok(observed) => observed,
            Err(error) => {
                tracing::warn!(launch_id = %launch.id, error = %error, "reviving Sandbox read failed");
                None
            }
        };
        if worker_reviving_sandbox_can_resume(
            sandbox_id.as_str(),
            launch.owner.as_str(),
            observed
                .as_ref()
                .map(|sandbox| (sandbox.id.as_str(), sandbox.owner.as_str(), sandbox.status)),
        ) {
            self.resume(
                launch,
                LaunchBlockedReason::SandboxPausedReviving,
                None,
                now,
            )
            .await
            .map(Some)
        } else {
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

    // formal: core — Keep existing blocks and refresh only their exact recorded service. | rules::worker_control_failure
    async fn handle_control_failure(
        &self,
        launch: Launch,
        failure: LaunchResourceError,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let block = launch.blocked_reason.clone().map(|reason| match reason {
            LaunchBlockedReason::ConnectionRequired { service } => {
                RetainedControlBlock::Connection(service)
            }
            other => RetainedControlBlock::Other(other),
        });
        let (reason, refresh) = match worker_control_failure(block) {
            ControlReadFailure::Settle => {
                return self.settle_resource_failure(launch, failure, now).await;
            }
            ControlReadFailure::RefreshAndReblock(service) => {
                let refresh = LaunchRequirementRefresh {
                    service: service.clone(),
                    state: ServiceRequirementState::Unknown,
                    checked_at: rfc3339_at(now),
                };
                (
                    LaunchBlockedReason::ConnectionRequired { service },
                    Some(refresh),
                )
            }
            ControlReadFailure::Reblock(reason) => (reason, None),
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
