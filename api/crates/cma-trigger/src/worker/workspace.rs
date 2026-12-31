use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::sandbox::{CreateWorkspace, Workspace};
use layer2_core::trigger_domain::Launch;

use crate::rules::{
    launch_resource_identity_matches, worker_agent_readback, worker_new_resource,
    worker_resolve_workspace, worker_wait_workspace_action, worker_wait_workspace_target,
    worker_workspace_origin, worker_workspace_profile_matches, LaunchProfilePin,
    LaunchResourceIdentity, ResolveWorkspaceAction, WaitWorkspaceAction, WaitWorkspaceTarget,
};

use super::driver::{LaunchResourceEffect, LaunchResourceError};
use super::effects::{worker_effect_kind, EffectOutcome};
use super::support::{domain_error, missing_resource, resource_assignment, validate_workspace_id};
use super::{FrozenLaunchContext, LaunchWorker, LaunchWorkerError};

macro_rules! profile_view {
    ($pin:expr, $profile:expr $(,)?) => {{
        use layer2_core::profiles::WorkspaceLocation;
        use $crate::rules::{WorkspaceLocationView, WorkspaceProfileView};
        let pin = $pin;
        let profile = $profile;
        let location = match &profile.location {
            WorkspaceLocation::RepositorySnapshot {
                url,
                reference,
                connection_id,
            } => WorkspaceLocationView::RepositorySnapshot {
                url,
                reference: reference.as_deref(),
                connection_id: connection_id.as_deref(),
            },
            WorkspaceLocation::PublicRepositorySnapshot {
                url,
                commit,
                operation_id,
            } => WorkspaceLocationView::PublicRepositorySnapshot {
                url,
                commit,
                operation_id,
            },
            WorkspaceLocation::GitRepository { url, reference } => {
                WorkspaceLocationView::GitRepository {
                    url,
                    reference: reference.as_deref(),
                }
            }
            WorkspaceLocation::Directory { name } => WorkspaceLocationView::Directory { name },
        };
        WorkspaceProfileView {
            pin,
            name: &profile.name,
            location,
            setup_commands: profile.setup_commands.iter().map(String::as_str).collect(),
            agent_profiles: profile
                .agent_profiles
                .iter()
                .map(|item| (item.id.as_str(), item.revision))
                .collect(),
        }
    }};
}
pub(super) use profile_view;

macro_rules! workspace_origin_view {
    ($origin:expr, $context:expr) => {{
        use layer2_core::sandbox::WorkspaceOrigin;
        use $crate::rules::WorkspaceOriginView;
        let origin = $origin;
        let context = $context;
        match origin {
            WorkspaceOrigin::Manual => WorkspaceOriginView::Manual,
            WorkspaceOrigin::SandboxProfile { index } => WorkspaceOriginView::Profile(
                context
                    .profiles
                    .sandbox
                    .content
                    .workspace_profiles
                    .get(usize::from(*index))
                    .map(|reference| (reference.id.as_str(), reference.revision)),
            ),
            WorkspaceOrigin::Trigger { launch_id } => WorkspaceOriginView::Trigger(launch_id),
            WorkspaceOrigin::Lifecycle { operation_id } => {
                WorkspaceOriginView::Lifecycle(operation_id)
            }
        }
    }};
}
pub(super) use workspace_origin_view;

impl LaunchWorker {
    // formal: core — Use the retained effect or read the original reused Workspace selected by the rule. | rules::worker_resolve_workspace
    pub(super) async fn resolve_workspace(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let recorded = launch
            .work
            .effect
            .as_ref()
            .map(|effect| worker_effect_kind!(effect.kind));
        match worker_resolve_workspace(recorded, resource_assignment!(&launch.resolution.workspace))
        {
            ResolveWorkspaceAction::Create => {
                self.create_workspace(launch, context, false, now).await
            }
            ResolveWorkspaceAction::ReadReused(id) => {
                let Some(workspace) = self.read_workspace(&launch, id, true, context, now).await?
                else {
                    return Ok(());
                };
                self.record_workspace(launch, workspace.id, true, now).await
            }
            ResolveWorkspaceAction::Refuse => self.fail_invalid_workspace(launch, now).await,
        }
    }

    // formal: core — Select the retained Workspace effect or assigned read, then act on its observed status. | rules::worker_wait_workspace_target
    pub(super) async fn wait_for_workspace(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let recorded = launch
            .work
            .effect
            .as_ref()
            .map(|effect| worker_effect_kind!(effect.kind));
        let (id, reused) = match worker_wait_workspace_target(
            recorded,
            resource_assignment!(&launch.resolution.workspace),
        ) {
            WaitWorkspaceTarget::Replace => {
                return self.create_workspace(launch, context, true, now).await;
            }
            WaitWorkspaceTarget::Read { id, reused } => (id, reused),
            WaitWorkspaceTarget::Refuse => return self.fail_invalid_workspace(launch, now).await,
        };
        let Some(workspace) = self
            .read_workspace(&launch, id, reused, context, now)
            .await?
        else {
            return Ok(());
        };
        match worker_wait_workspace_action(workspace.status, reused) {
            WaitWorkspaceAction::Ready => self.record_workspace_ready(launch, now).await,
            WaitWorkspaceAction::Defer => self.defer(launch, now).await,
            WaitWorkspaceAction::Replace => self.create_workspace(launch, context, true, now).await,
            WaitWorkspaceAction::Fail => {
                self.settle_resource_failure(launch, workspace_terminal(), now)
                    .await
            }
        }
    }

    // formal: core — Select an initial or replacement Workspace using the exact original assignment. | rules::worker_new_resource
    async fn create_workspace(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        replacing: bool,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let Ok(previous) = worker_new_resource(
            resource_assignment!(&launch.resolution.workspace),
            replacing,
        ) else {
            return self.fail_invalid_workspace(launch, now).await;
        };
        let previous = previous.cloned();
        let Some(sandbox_id) = launch.resolution.sandbox.id().cloned() else {
            return self.fail_invalid_workspace(launch, now).await;
        };
        let (caller, authority) = self.caller(&launch);
        let launch_id = launch.id.to_string();
        let request = CreateWorkspace {
            profile: context.revision.content.target.workspace_profile.clone(),
            confirmed_digest: launch.trust.workspace_digest.clone(),
        };
        let outcome = self
            .apply_effect(
                launch,
                LaunchResourceEffect::CreateWorkspace {
                    caller,
                    authority,
                    sandbox_id,
                    request,
                    launch_id,
                },
                now,
            )
            .await?;
        let EffectOutcome::Applied { launch, result_id } = outcome else {
            return Ok(());
        };
        let mut launch = *launch;
        let workspace_id = match validate_workspace_id(&result_id) {
            Ok(id) => id,
            Err(failure) => return self.settle_resource_failure(launch, failure, now).await,
        };
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = if let Some(previous) = previous {
            launch.replace_worker_reused_workspace(
                &self.config.holder,
                fence,
                &previous,
                workspace_id,
                at.clone(),
            )
        } else {
            launch.record_worker_workspace(
                &self.config.holder,
                fence,
                workspace_id,
                false,
                at.clone(),
            )
        }
        .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    async fn record_workspace(
        &self,
        mut launch: Launch,
        workspace_id: layer2_core::WorkspaceId,
        reused: bool,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .record_worker_workspace(&self.config.holder, fence, workspace_id, reused, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    async fn record_workspace_ready(
        &self,
        mut launch: Launch,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .record_worker_workspace_ready(&self.config.holder, fence, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    // formal: core — Read the selected Workspace, settle lookup refusal, then check the returned record before serving it. | rules::worker_agent_readback
    async fn read_workspace(
        &self,
        launch: &Launch,
        id: &layer2_core::WorkspaceId,
        reused: bool,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<Option<Workspace>, LaunchWorkerError> {
        let observed = self.resources.workspace(id).await;
        let workspace = match worker_agent_readback(observed, missing_resource("workspace")) {
            Ok(workspace) => workspace,
            Err(failure) => {
                self.settle_resource_failure(launch.clone(), failure, now)
                    .await?;
                return Ok(None);
            }
        };
        if !valid_workspace(&workspace, launch, context, reused) {
            self.settle_resource_failure(launch.clone(), invalid_workspace(), now)
                .await?;
            return Ok(None);
        }
        Ok(Some(workspace))
    }

    async fn fail_invalid_workspace(
        &self,
        launch: Launch,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        self.settle_resource_failure(launch, invalid_workspace(), now)
            .await
    }
}

// formal: core — Check exact owner, resource hierarchy, frozen profile and origin from the original Workspace fields. | rules::worker_workspace_profile_matches
fn valid_workspace(
    workspace: &Workspace,
    launch: &Launch,
    context: &FrozenLaunchContext,
    reused: bool,
) -> bool {
    let profile = &context.profiles.workspace;
    let origin = workspace_origin_view!(&workspace.origin, context);
    launch_resource_identity_matches(
        LaunchResourceIdentity {
            owner: launch.owner.as_str(),
            sandbox: launch.resolution.sandbox.id().map(|id| id.as_str()),
            workspace: launch.resolution.workspace.id().map(|id| id.as_str()),
            agent: None,
        },
        LaunchResourceIdentity {
            owner: workspace.owner.as_str(),
            sandbox: Some(workspace.sandbox_id.as_str()),
            workspace: Some(workspace.id.as_str()),
            agent: None,
        },
    ) && worker_workspace_profile_matches(
        &profile_view!(
            LaunchProfilePin {
                id: profile.profile_id.as_str(),
                revision: profile.revision,
                digest: &profile.digest,
            },
            &profile.content,
        ),
        &profile_view!(
            LaunchProfilePin {
                id: workspace.profile.id.as_str(),
                revision: workspace.profile.revision,
                digest: &workspace.profile.digest,
            },
            &workspace.profile.content,
        ),
    ) && worker_workspace_origin(
        origin,
        reused,
        launch.id.as_str(),
        (profile.profile_id.as_str(), profile.revision),
    )
}

// formal: no decision — Construct the fixed invalid-Workspace refusal.
fn invalid_workspace() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_workspace_invalid",
        "The Workspace selected for this launch is not usable",
    )
}

// formal: no decision — Construct the fixed terminal Workspace provisioning refusal.
fn workspace_terminal() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "workspace_provisioning_failed",
        "The Workspace could not be prepared for this launch",
    )
}
