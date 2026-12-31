use std::time::SystemTime;

use layer2_core::profiles::{AgentProvider, ModelAccess, SandboxProfileContent};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::{
    Sandbox, SandboxOrigin, SandboxStatus, WorkspaceOrigin, WorkspaceStatus,
};
use layer2_core::trigger_domain::{
    Launch, LaunchBlockedReason, LaunchRequirementRefresh, ResolvedResource,
    ServiceRequirementState, WorkspaceReusePolicy,
};

use crate::rules::{
    discovered_workspace_target, launch_resource_identity_matches, worker_agent_readback,
    worker_discover_workspace, worker_sandbox_origin, worker_sandbox_profile_matches,
    worker_sandbox_read_deferred, worker_service_repair_allowed, worker_service_repair_observation,
    worker_wait_sandbox_progress, worker_workspace_origin, worker_workspace_profile_matches,
    DiscoveredWorkspaceTarget, LaunchProfilePin, LaunchResourceIdentity, SandboxOriginView,
    SandboxProfileView, WaitSandboxProgress, WorkerServiceRepair, WorkerServiceStatus,
};

use super::driver::{LaunchResourceEffect, LaunchResourceError};
use super::support::{domain_error, missing_resource, resource_assignment};
use super::workspace::{profile_view, workspace_origin_view};
use super::{FrozenLaunchContext, LaunchWorker, LaunchWorkerError};

impl LaunchWorker {
    // formal: core — Validate the assigned Sandbox before using its observed status and exact failure evidence. | rules::worker_wait_sandbox_progress
    pub(super) async fn wait_for_sandbox_state(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let Some((id, reused)) =
            crate::rules::worker_assigned_resource(resource_assignment(&launch.resolution.sandbox))
        else {
            return self.fail_invalid_sandbox(launch, now).await;
        };
        let id = id.clone();
        let Some(sandbox) = self
            .read_sandbox(&launch, &id, reused, context, now)
            .await?
        else {
            return Ok(());
        };
        let failure = sandbox
            .failure
            .as_ref()
            .map(|failure| (failure.class.as_str(), failure.detail.as_str()));
        match worker_wait_sandbox_progress(sandbox.status, reused, failure) {
            WaitSandboxProgress::RecordReady => {
                self.record_sandbox_ready(launch, context, now).await
            }
            WaitSandboxProgress::Revive => {
                self.revive_waiting_sandbox(launch, id, reused, now).await
            }
            WaitSandboxProgress::BlockReviving => {
                self.block(
                    launch,
                    LaunchBlockedReason::SandboxPausedReviving,
                    None,
                    now,
                )
                .await?;
                Ok(())
            }
            WaitSandboxProgress::Replace => self.create_sandbox(launch, context, true, now).await,
            WaitSandboxProgress::RepairGrant(service) => {
                self.repair_or_block(launch, &sandbox, layer2_core::ServiceId::new(service), now)
                    .await
            }
            WaitSandboxProgress::Fail => {
                self.settle_resource_failure(launch, sandbox_terminal(), now)
                    .await
            }
            // Other in-flight transitions own the Sandbox until they settle.
            WaitSandboxProgress::Defer => self.defer(launch, now).await,
        }
    }

    // formal: core — Require one frozen reference to the service before refreshing it, then act on the exact returned state. | rules::worker_service_repair_allowed
    async fn repair_or_block(
        &self,
        launch: Launch,
        sandbox: &Sandbox,
        service: layer2_core::ServiceId,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let required = launch
            .requirements
            .services
            .iter()
            .map(|requirement| requirement.service.as_str())
            .collect::<Vec<_>>();
        if !worker_service_repair_allowed(service.as_str(), &required) {
            return self
                .settle_resource_failure(launch, invalid_service_failure(), now)
                .await;
        }
        let observed = self
            .resources
            .requirements(&launch.owner, std::slice::from_ref(&service))
            .await;
        let observation = match &observed {
            Ok(requirements) => match requirements.as_slice() {
                [requirement] => Some((
                    requirement.service.as_str(),
                    match requirement.state {
                        ServiceRequirementState::Satisfied => WorkerServiceStatus::Satisfied,
                        unmet => WorkerServiceStatus::Unmet(unmet),
                    },
                )),
                _ => None,
            },
            Err(error) => {
                tracing::warn!(launch_id = %launch.id, error = %error, "Sandbox service grant refresh failed");
                None
            }
        };
        match worker_service_repair_observation(service.as_str(), observation) {
            WorkerServiceRepair::Repair => {
                let (caller, _) = self.caller(&launch);
                let id = sandbox.id.clone();
                let launch_id = launch.id.to_string();
                let outcome = self
                    .apply_effect(
                        launch,
                        LaunchResourceEffect::RepairSandboxServiceGrant {
                            caller,
                            sandbox_id: id.clone(),
                            launch_id,
                        },
                        now,
                    )
                    .await?;
                self.after_wait_sandbox_effect(outcome, id, now).await
            }
            WorkerServiceRepair::Block(state) => {
                let refresh = LaunchRequirementRefresh {
                    service: service.clone(),
                    state: state.unwrap_or(ServiceRequirementState::Unknown),
                    checked_at: rfc3339_at(now),
                };
                self.block(
                    launch,
                    LaunchBlockedReason::ConnectionRequired { service },
                    Some(refresh),
                    now,
                )
                .await?;
                Ok(())
            }
        }
    }

    // formal: core — Qualify a discovered Workspace before committing readiness on the selected Sandbox. | rules::worker_discover_workspace
    async fn record_sandbox_ready(
        &self,
        mut launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let discovered = if should_discover_workspace(&launch, context) {
            let sandbox_id = launch
                .resolution
                .sandbox
                .id()
                .expect("resolved while waiting");
            match self
                .resources
                .matching_workspace(
                    &launch.owner,
                    sandbox_id,
                    &context.revision.content.target.workspace_profile.id,
                )
                .await
            {
                Ok(Some(workspace)) => {
                    if !valid_discovered_workspace(&workspace, &launch, context) {
                        return self
                            .settle_resource_failure(launch, invalid_discovered_workspace(), now)
                            .await;
                    }
                    Some(workspace.id)
                }
                Ok(None) => None,
                Err(failure) => {
                    return self.settle_resource_failure(launch, failure, now).await;
                }
            }
        } else {
            None
        };
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .record_worker_sandbox_ready(&self.config.holder, fence, discovered, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    // formal: core — Settle a refused Sandbox read or defer an exact validated Sandbox while its pause is in progress. | rules::worker_sandbox_read_deferred
    pub(super) async fn read_sandbox(
        &self,
        launch: &Launch,
        id: &layer2_core::SandboxId,
        reused: bool,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<Option<Sandbox>, LaunchWorkerError> {
        let observed = self.resources.sandbox(id).await;
        let sandbox = match worker_agent_readback(observed, missing_resource("sandbox")) {
            Ok(sandbox) => sandbox,
            Err(failure) => {
                self.settle_resource_failure(launch.clone(), failure, now)
                    .await?;
                return Ok(None);
            }
        };
        if !valid_sandbox(&sandbox, launch, context, reused) {
            self.settle_resource_failure(launch.clone(), invalid_sandbox(), now)
                .await?;
            return Ok(None);
        }
        // Resolution and progress both wait for pause to settle before
        // admitting revival. Replay of an accepted effect uses its own path.
        if worker_sandbox_read_deferred(sandbox.status) {
            self.defer(launch.clone(), now).await?;
            return Ok(None);
        }
        Ok(Some(sandbox))
    }

    pub(super) async fn fail_invalid_sandbox(
        &self,
        launch: Launch,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        self.settle_resource_failure(launch, invalid_sandbox(), now)
            .await
    }
}

fn valid_sandbox(
    sandbox: &Sandbox,
    launch: &Launch,
    context: &FrozenLaunchContext,
    reused: bool,
) -> bool {
    let profile = &context.profiles.sandbox;
    let origin = match &sandbox.origin {
        SandboxOrigin::Manual => SandboxOriginView::Manual,
        SandboxOrigin::Lifecycle { operation_id } => SandboxOriginView::Lifecycle(operation_id),
        SandboxOrigin::Trigger { launch_id } => SandboxOriginView::Trigger(launch_id),
    };
    launch_resource_identity_matches(
        LaunchResourceIdentity {
            owner: launch.owner.as_str(),
            sandbox: launch.resolution.sandbox.id().map(|id| id.as_str()),
            workspace: None,
            agent: None,
        },
        LaunchResourceIdentity {
            owner: sandbox.owner.as_str(),
            sandbox: Some(sandbox.id.as_str()),
            workspace: None,
            agent: None,
        },
    ) && worker_sandbox_profile_matches(
        &sandbox_profile_view(
            LaunchProfilePin {
                id: profile.profile_id.as_str(),
                revision: profile.revision,
                digest: &profile.digest,
            },
            &profile.content,
        ),
        &sandbox_profile_view(
            LaunchProfilePin {
                id: sandbox.profile.id.as_str(),
                revision: sandbox.profile.revision,
                digest: &sandbox.profile.digest,
            },
            &sandbox.profile.content,
        ),
    ) && worker_sandbox_origin(
        origin,
        reused,
        launch.id.as_str(),
        context.revision.publisher_deleted,
        context
            .revision
            .content
            .target
            .inline
            .as_ref()
            .map(|inline| inline.machine_included),
        sandbox.trigger_machine_image(),
    )
}

// formal: no decision — Borrow all frozen fields and preserve the exact model access tag.
fn sandbox_profile_view<'a>(
    pin: LaunchProfilePin<'a>,
    content: &'a SandboxProfileContent,
) -> SandboxProfileView<'a> {
    // A second Provider variant requires an explicit comparison in the view.
    let AgentProvider::Codex = content.agent_provider;
    SandboxProfileView {
        pin,
        cpu_millis: content.cpu_millis,
        memory_mib: content.memory_mib,
        runtime_image: content.runtime_image.as_deref(),
        service_scopes: content
            .service_scopes
            .iter()
            .map(|id| id.as_str())
            .collect(),
        managed_model_access: match content.model_access {
            ModelAccess::ChronoaiManaged => true,
            ModelAccess::OwnCredentials => false,
        },
        max_workspaces: content.max_workspaces,
        max_agents_per_workspace: content.max_agents_per_workspace,
        workspace_profiles: content
            .workspace_profiles
            .iter()
            .map(|reference| (reference.id.as_str(), reference.revision))
            .collect(),
        software_install_commands: content
            .software_install_commands
            .iter()
            .map(String::as_str)
            .collect(),
        environment_variables: content
            .environment_variables
            .iter()
            .map(|variable| (variable.name.as_str(), variable.value.as_str()))
            .collect(),
    }
}

// formal: core — Use the original frozen nested profile references to decide rediscovery. | rules::worker_discover_workspace
fn should_discover_workspace(launch: &Launch, context: &FrozenLaunchContext) -> bool {
    let target = &context.revision.content.target.workspace_profile;
    let nested = context
        .profiles
        .sandbox
        .content
        .workspace_profiles
        .iter()
        .map(|reference| (reference.id.as_str(), reference.revision))
        .collect::<Vec<_>>();
    worker_discover_workspace(
        launch.resolution.workspace.is_pending(),
        context.revision.content.reuse.workspace == WorkspaceReusePolicy::ReuseExisting,
        matches!(launch.resolution.sandbox, ResolvedResource::Created(_)),
        (target.id.as_str(), target.revision),
        &nested,
    )
}

// formal: core — Require the original discovered target and full frozen Workspace profile before reuse. | rules::worker_workspace_profile_matches
fn valid_discovered_workspace(
    workspace: &layer2_core::sandbox::Workspace,
    launch: &Launch,
    context: &FrozenLaunchContext,
) -> bool {
    let target = &context.revision.content.target.workspace_profile;
    let profile = &context.profiles.workspace;
    discovered_workspace_target(
        DiscoveredWorkspaceTarget {
            owner: launch.owner.as_str(),
            sandbox: launch.resolution.sandbox.id().map(|id| id.as_str()),
            profile_id: target.id.as_str(),
            revision: target.revision,
        },
        DiscoveredWorkspaceTarget {
            owner: workspace.owner.as_str(),
            sandbox: Some(workspace.sandbox_id.as_str()),
            profile_id: workspace.profile.id.as_str(),
            revision: workspace.profile.revision,
        },
        workspace.status == WorkspaceStatus::Removed,
    ) && worker_workspace_profile_matches(
        &profile_view(
            LaunchProfilePin {
                id: profile.profile_id.as_str(),
                revision: profile.revision,
                digest: &profile.digest,
            },
            &profile.content,
        ),
        &profile_view(
            LaunchProfilePin {
                id: workspace.profile.id.as_str(),
                revision: workspace.profile.revision,
                digest: &workspace.profile.digest,
            },
            &workspace.profile.content,
        ),
    ) && valid_workspace_origin(&workspace.origin, context)
}

// formal: core — Check the stored origin against the exact requested profile for a reused Workspace. | rules::worker_workspace_origin
fn valid_workspace_origin(origin: &WorkspaceOrigin, context: &FrozenLaunchContext) -> bool {
    let target = &context.revision.content.target.workspace_profile;
    worker_workspace_origin(
        workspace_origin_view(origin, context),
        true,
        "",
        (target.id.as_str(), target.revision),
    )
}

// formal: no decision — Construct the fixed invalid-Sandbox refusal.
fn invalid_sandbox() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_sandbox_invalid",
        "The Sandbox selected for this launch is not usable",
    )
}

// formal: no decision — Construct the fixed Sandbox recovery mismatch refusal.
pub(super) fn invalid_sandbox_result() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "sandbox_effect_mismatch",
        "Sandbox recovery returned a different resource",
    )
}

// formal: no decision — Construct the fixed Sandbox service-failure mismatch refusal.
fn invalid_service_failure() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "sandbox_service_failure_invalid",
        "Sandbox service failure does not match this launch",
    )
}

// formal: no decision — Construct the fixed invalid discovered Workspace refusal.
fn invalid_discovered_workspace() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "discovered_workspace_invalid",
        "A discovered Workspace does not match this launch",
    )
}

// formal: no decision — Construct the fixed terminal Sandbox provisioning refusal.
fn sandbox_terminal() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "sandbox_provisioning_failed",
        "The Sandbox could not be prepared for this launch",
    )
}
