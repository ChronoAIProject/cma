//! An existing visitor Agent supplies its retained pins after publisher erasure.
use super::agent::valid_creation_key;
use super::effects::{worker_effect_kind, worker_effect_state};
use super::support::{corrupt, missing_resource};
use super::{LaunchResourceError, LaunchWorker, LaunchWorkerError};
use crate::rules::{
    launch_resource_identity_matches, publisher_recheck_observation, publisher_retired_refusal,
    should_recheck_publisher, worker_agent_origin, worker_assigned_agent_id_matches,
    worker_profile_digest_matches, worker_publisher_revision_check,
    worker_retained_admission_allowed, worker_retained_agent_receipt_matches,
    worker_retained_agent_recovery, LaunchResourceIdentity, PublisherRevisionCheck,
    RetainedAgentRecovery, WorkerLaunchStep,
};
use layer2_core::profiles::{
    content_digest, AgentProfileRef, SandboxProfileRef, WorkspaceProfileRef,
};
use layer2_core::sandbox::{Agent, AgentOrigin};
use layer2_core::trigger_domain::{
    Launch, LaunchEffectKind, LaunchEffectState, LaunchWorkStep, ResolvedResource, TriggerTarget,
};

// formal: no decision — Construct the fixed publisher-retirement refusal.
pub(super) fn retired() -> LaunchResourceError {
    publisher_retired_refusal()
}

impl LaunchWorker {
    // formal: core — Recheck the publisher only for the exact terminal creation refusals. | rules::should_recheck_publisher
    pub(super) async fn recheck_publisher_refusal(
        &self,
        launch: &Launch,
        failure: LaunchResourceError,
    ) -> Result<LaunchResourceError, LaunchWorkerError> {
        // Temporary uncertainty must retain the retry path for an admission
        // that may already have committed. Only terminal creation refusals are
        // attributed to an independently observed erased publisher.
        if !should_recheck_publisher(failure.code, failure.retryable) {
            return Ok(failure);
        }
        self.recheck_publisher_erasure(launch, failure).await
    }

    // formal: core — Apply the erasure rule to the absence of a frozen revision and the actual erasure response. | rules::publisher_recheck_observation
    pub(super) async fn missing_trigger_revision(
        &self,
        launch: &Launch,
    ) -> Result<LaunchResourceError, LaunchWorkerError> {
        publisher_recheck_observation(None, self.resources.trigger_publisher_erased(launch).await)
            .map_err(|detail| corrupt(detail.into()))
    }

    // formal: core — Read the original Trigger revision and use its exact result to gate the erasure read. | rules::worker_publisher_revision_check
    pub(super) async fn recheck_publisher_erasure(
        &self,
        launch: &Launch,
        failure: LaunchResourceError,
    ) -> Result<LaunchResourceError, LaunchWorkerError> {
        let revision = self
            .resources
            .trigger_revision(&launch.trigger_id, &launch.revision_digest)
            .await;
        let original = match worker_publisher_revision_check(failure, revision) {
            PublisherRevisionCheck::ReadErasure(original) => original,
            PublisherRevisionCheck::Retry(failure) => return Ok(failure),
            PublisherRevisionCheck::Corrupt => {
                return Err(corrupt("frozen Trigger revision is not usable".into()));
            }
        };
        publisher_recheck_observation(
            original,
            self.resources.trigger_publisher_erased(launch).await,
        )
        .map_err(|detail| corrupt(detail.into()))
    }

    pub(super) async fn retained_agent_target(
        &self,
        launch: &Launch,
    ) -> Result<TriggerTarget, LaunchResourceError> {
        let (Some(sandbox_id), Some(workspace_id)) = (
            launch.resolution.sandbox.id(),
            launch.resolution.workspace.id(),
        ) else {
            return Err(retired());
        };
        let (agent, reused) = self.retained_agent(launch).await?;
        let valid_origin = worker_agent_origin(
            retained_trigger_origin(&agent.origin),
            reused,
            launch.trigger_id.as_str(),
            launch.id.as_str(),
        );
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
        let owner = launch.owner.as_str();
        let matches_parents = launch_resource_identity_matches(
            LaunchResourceIdentity {
                owner,
                sandbox: Some(sandbox_id.as_str()),
                workspace: Some(workspace_id.as_str()),
                agent: None,
            },
            LaunchResourceIdentity {
                owner: agent.owner.as_str(),
                sandbox: Some(agent.sandbox_id.as_str()),
                workspace: Some(agent.workspace_id.as_str()),
                agent: None,
            },
        );
        if !matches_parents
            || !valid_origin
            || !valid_creation_key(&agent)
            || agent.validate_conversation().is_err()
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
                &agent.profile.digest,
                content_digest(&agent.profile.content).ok().as_deref(),
            )
            || !worker_profile_digest_matches(
                &sandbox.profile.digest,
                content_digest(&sandbox.profile.content).ok().as_deref(),
            )
            || !worker_profile_digest_matches(
                &workspace.profile.digest,
                content_digest(&workspace.profile.content).ok().as_deref(),
            )
        {
            return Err(invalid_existing());
        }
        Ok(TriggerTarget {
            sandbox_profile: SandboxProfileRef::new(sandbox.profile.id, sandbox.profile.revision),
            workspace_profile: WorkspaceProfileRef::new(
                workspace.profile.id,
                workspace.profile.revision,
            ),
            agent_profile: AgentProfileRef::new(agent.profile.id, agent.profile.revision),
            inline: None,
        })
    }

    // formal: core — Check the assigned Agent's identity or allow only a retained Agent admission for its original started effect. | rules::worker_retained_admission_allowed
    async fn retained_agent(&self, launch: &Launch) -> Result<(Agent, bool), LaunchResourceError> {
        if let Some(id) = launch.resolution.agent.id() {
            let agent = self
                .resources
                .agent(id)
                .await?
                .ok_or_else(|| missing_resource("agent"))?;
            if !worker_assigned_agent_id_matches(id.as_str(), agent.id.as_str()) {
                return Err(invalid_existing());
            }
            return Ok((
                agent,
                matches!(launch.resolution.agent, ResolvedResource::Reused(_)),
            ));
        }
        let Some(effect) = launch.work.effect.as_ref().filter(|effect| {
            worker_retained_admission_allowed(
                retained_launch_step(launch.work.step),
                worker_effect_kind(effect.kind),
                worker_effect_state(effect.state),
            )
        }) else {
            return Err(retired());
        };
        let agent = self
            .resources
            .admitted_trigger_agent(launch)
            .await?
            .ok_or_else(retired)?;
        if !worker_retained_agent_receipt_matches(
            worker_effect_state(effect.state),
            effect.result_id.as_deref(),
            agent.id.as_str(),
        ) {
            return Err(invalid_existing());
        }
        let created_here = worker_agent_origin(
            retained_trigger_origin(&agent.origin),
            false,
            launch.trigger_id.as_str(),
            launch.id.as_str(),
        );
        Ok((agent, !created_here))
    }

    /// Recover only an already committed, exact admission. The empty publisher
    /// tombstone can never authorize a new CreateAgent effect.
    // formal: core — Read the retained admission first and apply the checked settlement for the recorded effect state. | rules::worker_retained_agent_recovery
    pub(super) async fn recover_retained_agent_effect(
        &self,
        mut launch: Launch,
        now: std::time::SystemTime,
    ) -> Result<Option<Launch>, LaunchWorkerError> {
        let (agent, _) = match self.retained_agent(&launch).await {
            Ok(agent) => agent,
            Err(error) => {
                self.settle_resource_failure(launch, error, now).await?;
                return Ok(None);
            }
        };
        let state = launch
            .work
            .effect
            .as_ref()
            .map(|effect| worker_effect_state(effect.state));
        let reconcile = match worker_retained_agent_recovery(state) {
            RetainedAgentRecovery::Retire => {
                self.settle_resource_failure(launch, retired(), now).await?;
                return Ok(None);
            }
            RetainedAgentRecovery::KeepApplied => return Ok(Some(launch)),
            RetainedAgentRecovery::Record { reconcile } => reconcile,
        };
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = layer2_core::rfc3339_at(now);
        let events = if reconcile {
            launch
                .reconcile_worker_effect(
                    &self.config.holder,
                    fence,
                    LaunchEffectKind::CreateAgent,
                    agent.id.to_string(),
                    at.clone(),
                )
                .map_err(super::support::domain_error)?
        } else {
            launch
                .mark_worker_effect_applied(
                    &self.config.holder,
                    fence,
                    agent.id.to_string(),
                    at.clone(),
                )
                .map_err(super::support::domain_error)?;
            vec![]
        };
        Ok(Some(self.commit(expected, launch, at, events).await?))
    }
}

// formal: no decision — Borrow the two stored Trigger origin fields when they exist.
fn retained_trigger_origin(origin: &AgentOrigin) -> Option<(&str, &str)> {
    match origin {
        AgentOrigin::Trigger {
            trigger_id,
            launch_id,
        } => Some((trigger_id.as_str(), launch_id.as_str())),
        AgentOrigin::Manual
        | AgentOrigin::Lifecycle { .. }
        | AgentOrigin::WorkspaceProfile { .. } => None,
    }
}

// formal: no decision — Project the complete durable work step to the corresponding checked tag.
fn retained_launch_step(step: LaunchWorkStep) -> WorkerLaunchStep {
    match step {
        LaunchWorkStep::ResolveSandbox => WorkerLaunchStep::ResolveSandbox,
        LaunchWorkStep::WaitForSandbox => WorkerLaunchStep::WaitForSandbox,
        LaunchWorkStep::ResolveWorkspace => WorkerLaunchStep::ResolveWorkspace,
        LaunchWorkStep::WaitForWorkspace => WorkerLaunchStep::WaitForWorkspace,
        LaunchWorkStep::ResolveAgent => WorkerLaunchStep::ResolveAgent,
        LaunchWorkStep::WaitForAgent => WorkerLaunchStep::WaitForAgent,
        LaunchWorkStep::DeliverFirstMessage => WorkerLaunchStep::DeliverFirstMessage,
        LaunchWorkStep::WaitForFirstMessage => WorkerLaunchStep::WaitForFirstMessage,
        LaunchWorkStep::Finish => WorkerLaunchStep::Finish,
        LaunchWorkStep::None => WorkerLaunchStep::None,
    }
}

// formal: no decision — Construct the fixed retained-conversation refusal.
fn invalid_existing() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_existing_conversation_invalid",
        "The retained conversation selected for this Launch is not usable",
    )
}
