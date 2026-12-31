use std::time::SystemTime;

use layer2_core::profiles::content_digest;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentStatus, CreateAgent, FirstMessageDelivery, FirstMessageRecord,
};
use layer2_core::trigger_domain::{Launch, LaunchEffectKind, LaunchState, ResolvedResource};

use crate::rules::{
    agent_creation_key_matches, agent_creation_namespace, frozen_resource_pin_matches,
    launch_resource_identity_matches, resolve_agent_action, worker_agent_effect_reused,
    worker_agent_existing_conversation, worker_agent_origin, worker_agent_previous_message,
    worker_agent_previous_origin, worker_agent_wait_action, worker_agent_wait_target,
    worker_first_message, worker_message_binding_matches, worker_ready_agent_origin,
    AgentCreationKind, AgentResolution, AgentWaitAction, FirstMessageCommandEvidence,
    FirstMessageObservation, LaunchProfilePin, LaunchResourceIdentity, RecordedAgentEffect,
    ResolveAgentAction,
};

use super::driver::{LaunchResourceEffect, LaunchResourceError};
use super::effects::EffectOutcome;
use super::support::{domain_error, missing_resource, valid_origin_id, validate_agent_id};
use super::{FrozenLaunchContext, LaunchWorker, LaunchWorkerError};

impl LaunchWorker {
    pub(super) async fn resolve_agent(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let effect = match launch.work.effect.as_ref() {
            Some(effect) if effect.kind == LaunchEffectKind::CreateAgent => {
                RecordedAgentEffect::CreateAgent
            }
            Some(_) => RecordedAgentEffect::Other,
            None => RecordedAgentEffect::Absent,
        };
        let resolution = match &launch.resolution.agent {
            ResolvedResource::Pending => AgentResolution::Pending,
            ResolvedResource::Reused(_) => AgentResolution::Reused,
            ResolvedResource::Created(_) => AgentResolution::Created,
        };
        match resolve_agent_action(effect, resolution) {
            ResolveAgentAction::Create => self.create_agent(launch, context, now).await,
            ResolveAgentAction::Refuse => self.fail_invalid_agent(launch, now).await,
            ResolveAgentAction::ReadReused => {
                let ResolvedResource::Reused(id) = &launch.resolution.agent else {
                    unreachable!("a reused Agent action requires a reused resolution");
                };
                let Some(agent) = self.read_agent(&launch, id, true, context, now).await? else {
                    return Ok(());
                };
                self.record_agent(launch, agent.id, true, now).await
            }
        }
    }

    pub(super) async fn wait_for_agent(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let assigned = match &launch.resolution.agent {
            ResolvedResource::Reused(id) => Some((id, true)),
            ResolvedResource::Created(id) => Some((id, false)),
            ResolvedResource::Pending => None,
        };
        let Some((id, reused)) = worker_agent_wait_target(launch.work.effect.is_some(), assigned)
        else {
            return self.fail_invalid_agent(launch, now).await;
        };
        let Some(agent) = self.read_agent(&launch, id, reused, context, now).await? else {
            return Ok(());
        };
        match worker_agent_wait_action(agent.status, agent.ready_at.as_deref()) {
            AgentWaitAction::Defer => self.defer(launch, now).await,
            AgentWaitAction::RecordReady => {
                self.record_agent_ready(launch, &agent, context, now).await
            }
            AgentWaitAction::FailTerminal => {
                self.settle_resource_failure(launch, agent_terminal(), now)
                    .await
            }
        }
    }

    fn create_agent<'a>(
        &'a self,
        launch: Launch,
        context: &'a FrozenLaunchContext,
        now: SystemTime,
    ) -> impl std::future::Future<Output = Result<(), LaunchWorkerError>> + 'a {
        Box::pin(self.create_agent_inner(launch, context, now))
    }

    async fn create_agent_inner(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let launch = if context.revision.publisher_deleted {
            let Some(launch) = self.recover_retained_agent_effect(launch, now).await? else {
                return Ok(());
            };
            launch
        } else {
            launch
        };
        if !launch.resolution.agent.is_pending() {
            return self.fail_invalid_agent(launch, now).await;
        }
        let Some(workspace_id) = launch.resolution.workspace.id().cloned() else {
            return self.fail_invalid_agent(launch, now).await;
        };
        let (caller, authority) = self.caller(&launch);
        let first_message = (!context.revision.content.first_message.is_empty())
            .then(|| context.revision.content.first_message.clone());
        let request = CreateAgent {
            profile: context.revision.content.target.agent_profile.clone(),
            title: None,
            first_message,
            origin: AgentOrigin::Trigger {
                trigger_id: launch.trigger_id.to_string(),
                launch_id: launch.id.to_string(),
            },
        };
        let initiation = launch.initiation.clone().map(Box::new);
        let outcome = self
            .apply_effect(
                launch,
                LaunchResourceEffect::CreateAgent {
                    initiation,
                    caller,
                    authority,
                    workspace_id,
                    request,
                    reuse_existing: context.revision.content.reuse.agent
                        == layer2_core::trigger_domain::AgentReusePolicy::ResumeExisting,
                },
                now,
            )
            .await?;
        let EffectOutcome::Applied { launch, result_id } = outcome else {
            return Ok(());
        };
        let mut launch = *launch;
        let agent_id = match validate_agent_id(&result_id) {
            Ok(id) => id,
            Err(failure) => return self.settle_resource_failure(launch, failure, now).await,
        };
        let reused = match self.resources.agent(&agent_id).await {
            Ok(Some(agent)) => {
                let origin_launch = match &agent.origin {
                    AgentOrigin::Trigger { launch_id, .. } => Some(launch_id.as_str()),
                    AgentOrigin::Manual
                    | AgentOrigin::Lifecycle { .. }
                    | AgentOrigin::WorkspaceProfile { .. } => None,
                };
                worker_agent_effect_reused(origin_launch, launch.id.as_str())
            }
            Ok(None) => {
                return self
                    .settle_resource_failure(launch, missing_resource("agent"), now)
                    .await
            }
            Err(failure) => return self.settle_resource_failure(launch, failure, now).await,
        };
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .record_worker_agent(&self.config.holder, fence, agent_id, reused, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    async fn record_agent(
        &self,
        mut launch: Launch,
        agent_id: layer2_core::AgentId,
        reused: bool,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .record_worker_agent(&self.config.holder, fence, agent_id, reused, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    async fn record_agent_ready(
        &self,
        mut launch: Launch,
        agent: &Agent,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let existing = worker_agent_existing_conversation(
            matches!(launch.resolution.agent, ResolvedResource::Reused(_)),
            launch.input_binding_sha256.is_some(),
            launch.first_message_command.is_some(),
        );
        let first_message = match expected_first_message(&launch, agent, context) {
            _ if launch.first_message == FirstMessageDelivery::Completed && existing => None,
            Ok(Some(record)) if previous_launch_message(&launch, agent, record) => None,
            Ok(record) => record,
            Err(_) if existing => None,
            Err(failure) => return self.settle_resource_failure(launch, failure, now).await,
        };
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = if first_message.is_none() && existing {
            launch.record_worker_existing_conversation_ready(
                &self.config.holder,
                fence,
                &agent.id,
                at.clone(),
            )
        } else {
            launch.record_worker_agent_ready(
                &self.config.holder,
                fence,
                &agent.id,
                first_message,
                at.clone(),
            )
        }
        .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    pub(super) async fn observe_first_message(
        &self,
        mut launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let (id, reused) = match &launch.resolution.agent {
            ResolvedResource::Reused(id) => (id.clone(), true),
            ResolvedResource::Created(id) => (id.clone(), false),
            ResolvedResource::Pending => return self.fail_invalid_agent(launch, now).await,
        };
        let Some(agent) = self.read_agent(&launch, &id, reused, context, now).await? else {
            return Ok(());
        };
        let record = match expected_first_message(&launch, &agent, context) {
            Ok(Some(record)) => record,
            Ok(None) | Err(_) => {
                return self
                    .settle_resource_failure(launch, invalid_first_message(), now)
                    .await
            }
        };
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = if previous_launch_message(&launch, &agent, record) {
            launch.record_worker_existing_conversation_ready(
                &self.config.holder,
                fence,
                &agent.id,
                at.clone(),
            )
        } else if launch.input_protocol.is_none()
            && launch.first_message == FirstMessageDelivery::Queued
            && record.state == FirstMessageDelivery::Failed
            && record.attempt == 0
        {
            // Legacy launches have no durable cursor for a command refused
            // before dispatch. Surface the failure without inventing a send.
            let verified = record.common_binding.as_ref().is_some_and(|binding| {
                binding.require_launch(&launch).is_ok() && binding.require_agent(&agent).is_ok()
            });
            tracing::warn!(
                launch_id = %launch.id,
                step = ?launch.work.step,
                verified,
                "Launch observed a first-message failure before dispatch"
            );
            let failure = if verified {
                LaunchResourceError::terminal(
                    "first_message_failed",
                    "The first message could not be delivered",
                )
            } else {
                invalid_first_message()
            };
            return self.settle_resource_failure(launch, failure, now).await;
        } else {
            launch.record_worker_first_message(
                &self.config.holder,
                fence,
                &agent.id,
                record,
                rfc3339_at(now + self.config.poll_delay),
                at.clone(),
            )
        }
        .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    async fn read_agent(
        &self,
        launch: &Launch,
        id: &layer2_core::AgentId,
        reused: bool,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<Option<Agent>, LaunchWorkerError> {
        let agent = match self.resources.agent(id).await {
            Ok(Some(agent)) => agent,
            Ok(None) => {
                self.settle_resource_failure(launch.clone(), missing_resource("agent"), now)
                    .await?;
                return Ok(None);
            }
            Err(failure) => {
                self.settle_resource_failure(launch.clone(), failure, now)
                    .await?;
                return Ok(None);
            }
        };
        if !valid_agent(&agent, launch, context, reused) {
            self.settle_resource_failure(launch.clone(), invalid_agent(), now)
                .await?;
            return Ok(None);
        }
        Ok(Some(agent))
    }

    async fn fail_invalid_agent(
        &self,
        launch: Launch,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        self.settle_resource_failure(launch, invalid_agent(), now)
            .await
    }

    pub(super) async fn finish(
        &self,
        mut launch: Launch,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        if launch.state == LaunchState::MessagePending {
            let expected = launch.revision;
            let fence = self.fence(&launch)?;
            let at = rfc3339_at(now);
            let events = launch
                .finish_worker_launch(&self.config.holder, fence, at.clone())
                .map_err(domain_error)?;
            self.commit(expected, launch, at, events).await?;
            return Ok(());
        }
        if launch.state != LaunchState::Ready {
            return Err(LaunchWorkerError::Corrupt(
                "Finish work was claimed outside a ready transition".into(),
            ));
        }
        let Some(id) = launch.resolution.agent.id().cloned() else {
            return self.defer(launch, now).await;
        };
        let agent = match self.resources.agent(&id).await {
            Ok(Some(agent)) if valid_ready_agent(&agent, &launch) => agent,
            Ok(_) => {
                return self
                    .settle_resource_failure(launch, invalid_agent(), now)
                    .await
            }
            Err(failure) => return self.settle_resource_failure(launch, failure, now).await,
        };
        if !matches!(agent.status, AgentStatus::Stopped | AgentStatus::Deleted) {
            return self.defer(launch, now).await;
        }
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .complete_worker_launch(
                &self.config.holder,
                fence,
                &agent.id,
                agent.status,
                at.clone(),
            )
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }
}

fn valid_agent(
    agent: &Agent,
    launch: &Launch,
    context: &FrozenLaunchContext,
    reused: bool,
) -> bool {
    let profile = &context.profiles.agent;
    let origin = match &agent.origin {
        AgentOrigin::Trigger {
            trigger_id,
            launch_id,
        } => Some((
            trigger_id.as_str(),
            launch_id.as_str(),
            reused && valid_origin_id(launch_id),
        )),
        AgentOrigin::Manual
        | AgentOrigin::Lifecycle { .. }
        | AgentOrigin::WorkspaceProfile { .. } => None,
    };
    let origin_valid = worker_agent_origin(
        origin,
        reused,
        launch.trigger_id.as_str(),
        launch.id.as_str(),
    );
    agent_identity_matches(agent, launch)
        && frozen_resource_pin_matches(
            LaunchProfilePin {
                id: profile.profile_id.as_str(),
                revision: profile.revision,
                digest: &profile.digest,
            },
            LaunchProfilePin {
                id: agent.profile.id.as_str(),
                revision: agent.profile.revision,
                digest: &agent.profile.digest,
            },
            agent.profile.content == profile.content,
        )
        && origin_valid
        && valid_creation_key(agent)
        && agent.validate_conversation().is_ok()
        && (!matches!(
            agent.status,
            AgentStatus::Ready
                | AgentStatus::Working
                | AgentStatus::WaitingApproval
                | AgentStatus::Paused
        ) || agent.ready_at.is_some())
}

fn valid_ready_agent(agent: &Agent, launch: &Launch) -> bool {
    let reused = matches!(launch.resolution.agent, ResolvedResource::Reused(_));
    let origin = match &agent.origin {
        AgentOrigin::Trigger {
            trigger_id,
            launch_id,
        } => Some((trigger_id.as_str(), !reused && valid_origin_id(launch_id))),
        AgentOrigin::Manual
        | AgentOrigin::Lifecycle { .. }
        | AgentOrigin::WorkspaceProfile { .. } => None,
    };
    let origin_valid = worker_ready_agent_origin(reused, origin, launch.trigger_id.as_str());
    agent_identity_matches(agent, launch)
        && origin_valid
        && valid_creation_key(agent)
        && agent.validate_conversation().is_ok()
        && agent.ready_at.is_some()
}

// formal: core — Project the Agent owner and complete resolved hierarchy into the exact identity decision. | rules::launch_resource_identity_matches
fn agent_identity_matches(agent: &Agent, launch: &Launch) -> bool {
    launch_resource_identity_matches(
        LaunchResourceIdentity {
            owner: launch.owner.as_str(),
            sandbox: launch.resolution.sandbox.id().map(|id| id.as_str()),
            workspace: launch.resolution.workspace.id().map(|id| id.as_str()),
            agent: launch.resolution.agent.id().map(|id| id.as_str()),
        },
        LaunchResourceIdentity {
            owner: agent.owner.as_str(),
            sandbox: Some(agent.sandbox_id.as_str()),
            workspace: Some(agent.workspace_id.as_str()),
            agent: Some(agent.id.as_str()),
        },
    )
}

pub(super) fn valid_creation_key(agent: &Agent) -> bool {
    let (kind, valid_lifecycle) = match &agent.origin {
        AgentOrigin::Manual => (AgentCreationKind::Manual, false),
        AgentOrigin::Lifecycle { operation_id } => {
            (AgentCreationKind::Lifecycle, valid_origin_id(operation_id))
        }
        AgentOrigin::WorkspaceProfile { .. } => (AgentCreationKind::WorkspaceProfile, false),
        AgentOrigin::Trigger { .. } => (AgentCreationKind::Trigger, false),
    };
    let Some(prefix) =
        agent_creation_namespace(kind, agent.creation_key.as_bytes(), valid_lifecycle)
    else {
        return false;
    };
    let suffix = match &agent.origin {
        AgentOrigin::Manual => Some(agent.id.to_string()),
        AgentOrigin::Lifecycle { .. } | AgentOrigin::Trigger { .. } => {
            content_digest(&agent.origin).ok()
        }
        AgentOrigin::WorkspaceProfile { index } => Some(format!("{}:{index}", agent.workspace_id)),
    };
    let expected = suffix.map(|suffix| format!("{prefix}{suffix}"));
    agent_creation_key_matches(expected.as_deref(), &agent.creation_key)
}

// An Agent selected during creation can be either a prepared Agent accepting
// this launch's first message or a conversation carrying an earlier launch's.
// Identical prompt text alone cannot distinguish them.
fn previous_launch_message(launch: &Launch, agent: &Agent, record: &FirstMessageRecord) -> bool {
    if !worker_agent_existing_conversation(
        matches!(launch.resolution.agent, ResolvedResource::Reused(_)),
        launch.input_binding_sha256.is_some(),
        launch.first_message_command.is_some(),
    ) || !worker_agent_previous_message(
        launch.first_message,
        launch.first_message_evidence.is_some(),
    ) {
        return false;
    }
    let previous = if let Some(binding) = &record.common_binding {
        worker_agent_previous_origin(binding.launch_id().map(|id| id.as_str()), launch.id.as_str())
            && binding.require_agent(agent).is_ok()
    } else {
        let origin_launch = match &agent.origin {
            AgentOrigin::Trigger { launch_id, .. } => Some(launch_id.as_str()),
            AgentOrigin::Manual
            | AgentOrigin::Lifecycle { .. }
            | AgentOrigin::WorkspaceProfile { .. } => None,
        };
        worker_agent_previous_origin(origin_launch, launch.id.as_str())
    };
    if previous {
        tracing::info!(
            launch_id = %launch.id,
            step = ?launch.work.step,
            delivery = ?record.state,
            bound = record.common_binding.is_some(),
            "Launch identified an earlier conversation's first message"
        );
    }
    previous
}

fn expected_first_message<'a>(
    launch: &Launch,
    agent: &'a Agent,
    context: &FrozenLaunchContext,
) -> Result<Option<&'a FirstMessageRecord>, LaunchResourceError> {
    if let Some(command) = &launch.first_message_command {
        let binding = agent
            .conversation
            .first_message
            .as_ref()
            .and_then(|record| record.common_binding.as_ref())
            .ok_or_else(invalid_first_message)?;
        let receipt = binding.receipt();
        if !worker_message_binding_matches(
            FirstMessageCommandEvidence {
                launch: Some(launch.id.as_str()),
                agent: command.agent_id.as_str(),
                command: command.command_id.as_str(),
                response: Some(command.response_id.as_str()),
            },
            FirstMessageCommandEvidence {
                launch: binding.launch_id().map(|id| id.as_str()),
                agent: agent.id.as_str(),
                command: receipt.envelope.command_id.as_str(),
                response: receipt.response_id.as_ref().map(|id| id.as_str()),
            },
        ) {
            return Err(invalid_first_message());
        }
    }
    let stored = agent.conversation.first_message.as_ref();
    let evidence = stored.map(FirstMessageRecord::validation_evidence);
    let observed = evidence
        .as_ref()
        .map(|(record, digest)| FirstMessageObservation {
            record,
            computed_digest: digest.as_deref(),
        });
    worker_first_message(
        context.revision.publisher_deleted,
        &context.revision.content.first_message,
        &agent.creation_key,
        observed,
        invalid_first_message(),
    )?;
    Ok(stored)
}

// formal: no decision — Construct the fixed invalid-Agent refusal.
fn invalid_agent() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_agent_invalid",
        "The Agent selected for this launch is not usable",
    )
}

// formal: no decision — Construct the fixed invalid first-message evidence refusal.
fn invalid_first_message() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_first_message_invalid",
        "First-message delivery evidence is not usable",
    )
}

// formal: no decision — Construct the fixed terminal Agent provisioning refusal.
fn agent_terminal() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "agent_start_failed",
        "The Agent could not be started for this launch",
    )
}
