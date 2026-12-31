use layer2_core::profiles::{
    content_digest, AgentProfileRef, SandboxProfileRef, WorkspaceProfileRef,
};
use layer2_core::sandbox::AgentOrigin;
use layer2_core::trigger_domain::{Launch, TriggerTarget};

use crate::rules::{
    launch_resource_identity_matches, worker_existing_agent_origin, worker_profile_digest_matches,
    worker_source_launch_identity_matches, ExistingAgentOrigin, ExistingAgentOriginAction,
    LaunchResourceIdentity,
};

use super::agent::valid_creation_key;
use super::support::{existing_conversation_slots, missing_resource};
use super::{LaunchResourceError, LaunchWorker};

impl LaunchWorker {
    pub(super) async fn existing_conversation_target(
        &self,
        launch: &Launch,
        machine: bool,
    ) -> Result<Option<TriggerTarget>, LaunchResourceError> {
        let Some((sandbox_id, workspace_id, agent_id)) = existing_conversation_slots(launch) else {
            return Ok(None);
        };
        let agent = self
            .resources
            .agent(agent_id)
            .await?
            .ok_or_else(|| missing_resource("agent"))?;
        let owner = launch.owner.as_str();
        let target = LaunchResourceIdentity {
            owner,
            sandbox: Some(sandbox_id.as_str()),
            workspace: Some(workspace_id.as_str()),
            agent: Some(agent_id.as_str()),
        };
        let observed_agent = LaunchResourceIdentity {
            owner: agent.owner.as_str(),
            sandbox: Some(agent.sandbox_id.as_str()),
            workspace: Some(agent.workspace_id.as_str()),
            agent: Some(agent.id.as_str()),
        };
        let origin = match &agent.origin {
            AgentOrigin::Trigger {
                trigger_id,
                launch_id,
            } => ExistingAgentOrigin::Trigger {
                trigger: trigger_id,
                launch: launch_id,
            },
            AgentOrigin::WorkspaceProfile { .. } => ExistingAgentOrigin::WorkspaceProfile {
                warm: agent.work.warm_conversation_id.is_some(),
            },
            _ => ExistingAgentOrigin::Other,
        };
        let origin_matches = match worker_existing_agent_origin(origin, launch.trigger_id.as_str())
        {
            ExistingAgentOriginAction::Validate => true,
            ExistingAgentOriginAction::ReadSource => self
                .launches
                .source_launch(&launch.owner, &agent.id, Some(&launch.trigger_id))
                .await
                .map_err(|_| {
                    LaunchResourceError::retryable(
                        "launch_source_unavailable",
                        "The existing conversation source could not be read",
                    )
                })?
                .is_some_and(|source| {
                    worker_source_launch_identity_matches(
                        launch.trigger_id.as_str(),
                        source.trigger_id.as_str(),
                        LaunchResourceIdentity {
                            owner: source.owner.as_str(),
                            sandbox: source.resolution.sandbox.id().map(|id| id.as_str()),
                            workspace: source.resolution.workspace.id().map(|id| id.as_str()),
                            agent: source.resolution.agent.id().map(|id| id.as_str()),
                        },
                        LaunchResourceIdentity {
                            owner: agent.owner.as_str(),
                            sandbox: Some(agent.sandbox_id.as_str()),
                            workspace: Some(agent.workspace_id.as_str()),
                            agent: Some(agent.id.as_str()),
                        },
                    )
                }),
            ExistingAgentOriginAction::Refuse => false,
            ExistingAgentOriginAction::Skip => return Ok(None),
        };
        if !launch_resource_identity_matches(target, observed_agent)
            || !origin_matches
            || !valid_creation_key(&agent)
            || agent.validate_conversation().is_err()
        {
            return Err(invalid_existing());
        }
        let sandbox = self
            .resources
            .sandbox(sandbox_id)
            .await?
            .ok_or_else(|| missing_resource("sandbox"))?;
        let workspace = self
            .resources
            .workspace(workspace_id)
            .await?
            .ok_or_else(|| missing_resource("workspace"))?;
        if sandbox.trigger_machine_image().is_some() != machine
            || !launch_resource_identity_matches(
                LaunchResourceIdentity {
                    owner,
                    sandbox: Some(sandbox_id.as_str()),
                    workspace: None,
                    agent: None,
                },
                LaunchResourceIdentity {
                    owner: sandbox.owner.as_str(),
                    sandbox: Some(sandbox.id.as_str()),
                    workspace: None,
                    agent: None,
                },
            )
            || !launch_resource_identity_matches(
                LaunchResourceIdentity {
                    owner,
                    sandbox: Some(sandbox_id.as_str()),
                    workspace: Some(workspace_id.as_str()),
                    agent: None,
                },
                LaunchResourceIdentity {
                    owner: workspace.owner.as_str(),
                    sandbox: Some(workspace.sandbox_id.as_str()),
                    workspace: Some(workspace.id.as_str()),
                    agent: None,
                },
            )
            || !worker_profile_digest_matches(
                &sandbox.profile.digest,
                content_digest(&sandbox.profile.content).ok().as_deref(),
            )
            || !worker_profile_digest_matches(
                &workspace.profile.digest,
                content_digest(&workspace.profile.content).ok().as_deref(),
            )
            || !worker_profile_digest_matches(
                &agent.profile.digest,
                content_digest(&agent.profile.content).ok().as_deref(),
            )
        {
            return Err(invalid_existing());
        }
        // Reopening work retains its original pins even if the publisher changed targets.
        Ok(Some(TriggerTarget {
            sandbox_profile: SandboxProfileRef {
                id: sandbox.profile.id,
                revision: sandbox.profile.revision,
            },
            inline: None,
            workspace_profile: WorkspaceProfileRef {
                id: workspace.profile.id,
                revision: workspace.profile.revision,
            },
            agent_profile: AgentProfileRef {
                id: agent.profile.id,
                revision: agent.profile.revision,
            },
        }))
    }
}

// formal: no decision — Construct the fixed existing-conversation refusal.
fn invalid_existing() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_existing_conversation_invalid",
        "The existing conversation selected for this launch is not usable",
    )
}
