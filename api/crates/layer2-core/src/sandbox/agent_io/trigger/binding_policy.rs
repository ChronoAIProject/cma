use crate::ids::{AgentCommandId, AgentId, AgentResponseId, LaunchId};
use crate::profiles::content_digest;
use crate::resource_access::{ResourceOwner, ResourcePolicyFence};
use crate::sandbox::agent_io::AdmissionIntegrity as _;
use crate::sandbox::store::{AgentAdmission, SandboxMutationGuard};
use crate::sandbox::{Agent, AgentOrigin, FirstMessageDelivery, FirstMessagePurpose, Sandbox};
use crate::trigger_domain::Launch;
use crate::trigger_domain::LaunchInputProtocolPolicy as _;
use cma_sandbox_domain::trigger_first_message_binding::{
    TriggerFirstMessageBinding, TriggerFirstMessageBindingFields, TriggerFirstMessageOnboarding,
};

use super::super::*;

// Onboarding follows the Agent startup lifecycle. The shared receipt schema
// requires a timestamp, so use its maximum RFC3339 value for this source.
const ONBOARDING_QUEUE_DEADLINE: &str = "9999-12-31T23:59:59Z";

/// Runs admission and live validation against the existing command ledger and launch policy.
pub trait TriggerFirstMessagePolicy: Sized {
    fn prepare(
        launch: &Launch,
        admission: &AgentAdmission,
        agent: &Agent,
        parent: &Sandbox,
        policy: ResourcePolicyFence,
        owner: ResourceOwner,
        ids: (AgentCommandId, AgentResponseId),
    ) -> Result<(Self, CommandReservation), CommandLedgerError>;
    fn prepare_onboarding(
        admission: &AgentAdmission,
        agent: &Agent,
        parent: &Sandbox,
        policy: ResourcePolicyFence,
        owner: ResourceOwner,
        ids: (AgentCommandId, AgentResponseId),
    ) -> Result<(Self, CommandReservation), CommandLedgerError>;
    fn bind_receipt(&mut self, command: &AdmittedAgentCommand) -> Result<(), CommandLedgerError>;
    fn digest(&self) -> Result<String, CommandLedgerError>;
    fn require_launch(&self, launch: &Launch) -> Result<(), CommandLedgerError>;
    fn require_admission(&self, admission: &AgentAdmission) -> Result<(), CommandLedgerError>;
    fn require_agent(&self, agent: &Agent) -> Result<(), CommandLedgerError>;
    fn require_parent(
        &self,
        parent: &Sandbox,
        owner: &ResourceOwner,
    ) -> Result<(), CommandLedgerError>;
    fn require_command(&self, command: &AdmittedAgentCommand) -> Result<(), CommandLedgerError>;
}

impl TriggerFirstMessagePolicy for TriggerFirstMessageBinding {
    /// Called by trusted atomic Agent admission after loading the accepted Launch.
    fn prepare(
        launch: &Launch,
        admission: &AgentAdmission,
        agent: &Agent,
        parent: &Sandbox,
        policy: ResourcePolicyFence,
        owner: ResourceOwner,
        ids: (AgentCommandId, AgentResponseId),
    ) -> Result<(Self, CommandReservation), CommandLedgerError> {
        let (mut binding, request) = prepare_trigger(admission, agent, parent, policy, owner, ids)?;
        if launch.owner != agent.owner
            || binding.launch_id() != Some(&launch.id)
            || binding.retained_fields().legacy_trigger_id.as_deref()
                != Some(launch.trigger_id.as_str())
            || launch.resolution.sandbox.id() != Some(&agent.sandbox_id)
            || launch.resolution.workspace.id() != Some(&agent.workspace_id)
            || launch
                .resolution
                .agent
                .id()
                .is_some_and(|id| id != &agent.id)
        {
            return Err(CommandLedgerError::NotAdmissible);
        }
        if let Some(protocol) = &launch.input_protocol {
            protocol
                .require_launch(launch)
                .map_err(|_| CommandLedgerError::Corrupt)?;
            launch
                .initiation
                .as_ref()
                .ok_or(CommandLedgerError::Corrupt)?
                .require_agent_admission(admission)
                .map_err(|_| CommandLedgerError::NotAdmissible)?;
            binding.set_launch_protocol(protocol.clone());
        }
        Ok((binding, request))
    }

    fn prepare_onboarding(
        admission: &AgentAdmission,
        agent: &Agent,
        parent: &Sandbox,
        policy: ResourcePolicyFence,
        owner: ResourceOwner,
        ids: (AgentCommandId, AgentResponseId),
    ) -> Result<(Self, CommandReservation), CommandLedgerError> {
        let AgentOrigin::Lifecycle { operation_id } = &admission.origin else {
            return Err(CommandLedgerError::Invalid);
        };
        let actor = admission
            .created_by
            .clone()
            .ok_or(CommandLedgerError::Invalid)?;
        let first = agent
            .conversation
            .first_message
            .as_ref()
            .ok_or(CommandLedgerError::Invalid)?;
        let mut binding_and_request = prepare_common(
            admission,
            agent,
            parent,
            policy,
            owner,
            actor,
            AgentCommandSource {
                kind: AgentSourceKind::Onboarding,
                reference: operation_id.clone(),
            },
            format!("onboarding-first:{}", agent.creation_key),
            ids,
        )?;
        binding_and_request
            .0
            .set_onboarding(TriggerFirstMessageOnboarding {
                operation_id: operation_id.clone(),
                purpose: first.purpose.ok_or(CommandLedgerError::Invalid)?,
                desktop: first.desktop,
            });
        binding_and_request.0.require_agent(agent)?;
        Ok(binding_and_request)
    }

    fn bind_receipt(&mut self, command: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
        let fields = self.retained_fields();
        if fields.receipt.envelope != command.receipt.envelope
            || fields.receipt.response_id != command.receipt.response_id
            || fields.receipt.admitted_at != command.receipt.admitted_at
            || fields.receipt.event_cursor != command.receipt.event_cursor
            || command.receipt.agent_order != 1
        {
            return Err(CommandLedgerError::Conflict);
        }
        self.replace_receipt(command.receipt.clone());
        self.require_command(command)
    }
    fn digest(&self) -> Result<String, CommandLedgerError> {
        content_digest(self).map_err(|_| CommandLedgerError::Corrupt)
    }
    fn require_launch(&self, launch: &Launch) -> Result<(), CommandLedgerError> {
        let fields = self.retained_fields();
        let source_matches = match (&fields.protocol, &fields.legacy_trigger_id) {
            (Some(protocol), None) => {
                protocol.require_launch(launch).is_ok()
                    && launch.input_binding_sha256.as_ref() == Some(&self.digest()?)
            }
            (None, Some(trigger_id)) => {
                trigger_id == launch.trigger_id.as_str() && launch.input_binding_sha256.is_none()
            }
            _ => false,
        };
        if !source_matches
            || fields.onboarding.is_some()
            || fields.launch_id.as_ref() != Some(&launch.id)
            || launch.input_protocol != fields.protocol
            || fields.receipt.envelope.actor
                != (AgentActor::Trigger {
                    subject: launch.owner.clone(),
                    launch_id: launch.id.clone(),
                })
            || launch.resolution.workspace.id() != Some(&fields.workspace_id)
            || launch.resolution.sandbox.id() != Some(&fields.sandbox_id)
            || launch
                .resolution
                .agent
                .id()
                .is_some_and(|agent| agent != self.agent_id())
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(())
    }
    fn require_admission(&self, admission: &AgentAdmission) -> Result<(), CommandLedgerError> {
        let fields = self.retained_fields();
        if fields.creation_key != admission.creation_key
            || fields.creation_fingerprint
                != admission
                    .fingerprint()
                    .map_err(|_| CommandLedgerError::Corrupt)?
        {
            return Err(CommandLedgerError::IdempotencyConflict);
        }
        Ok(())
    }
    fn require_agent(&self, agent: &Agent) -> Result<(), CommandLedgerError> {
        let fields = self.retained_fields();
        fields
            .receipt
            .validate_integrity()
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let first = agent
            .conversation
            .first_message
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let envelope = &fields.receipt.envelope;
        let valid_source = match (&fields.launch_id, &fields.onboarding) {
            (Some(launch_id), None) => {
                fields.protocol.is_some() != fields.legacy_trigger_id.is_some()
                    && envelope.source.kind == AgentSourceKind::Trigger
                    && envelope.source.reference == launch_id.as_str()
                    && envelope.actor
                        == (AgentActor::Trigger {
                            subject: agent.owner.clone(),
                            launch_id: launch_id.clone(),
                        })
            }
            (None, Some(onboarding)) => {
                fields.protocol.is_none()
                    && fields.legacy_trigger_id.is_none()
                    && envelope.source.kind == AgentSourceKind::Onboarding
                    && envelope.source.reference == onboarding.operation_id
                    && envelope.actor.ordinary_subject() == Some(&agent.owner)
                    && agent.origin
                        == (AgentOrigin::Lifecycle {
                            operation_id: onboarding.operation_id.clone(),
                        })
                    && fields.creation_fingerprint == agent.creation_fingerprint
                    && first.purpose == Some(onboarding.purpose)
                    && first.desktop == onboarding.desktop
            }
            _ => false,
        };
        if fields.schema_version != 1
            || !valid_source
            || self.agent_id() != &agent.id
            || fields.agent_created_at != agent.created_at
            || fields.workspace_id != agent.workspace_id
            || &fields.worktree_id
                != if self.is_onboarding() {
                    agent.creation_worktree_id()
                } else {
                    &agent.worktree_id
                }
            || fields.sandbox_id != agent.sandbox_id
            || fields.profile_digest != agent.profile.digest
            || fields.origin_key != agent.creation_key
            || fields.origin_key != first.origin_key
            || fields.payload_sha256 != first.payload_sha256
            || fields.queued_at != first.queued_at
            || fields.receipt.envelope.command != AgentCommand::message(first.text.clone())
            || first.recovery_generation != 0
            || first.attempt > 1
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(())
    }
    fn require_parent(
        &self,
        parent: &Sandbox,
        owner: &ResourceOwner,
    ) -> Result<(), CommandLedgerError> {
        let fields = self.retained_fields();
        if parent.id != fields.sandbox_id
            || parent.created_at != fields.sandbox_created_at
            || owner != &fields.receipt.envelope.owner
            || owner
                != &(ResourceOwner::Person {
                    subject: parent.owner.clone(),
                })
        {
            return Err(CommandLedgerError::NotAdmissible);
        }
        Ok(())
    }
    fn require_command(&self, command: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
        command.validate()?;
        let fields = self.retained_fields();
        if fields.receipt != command.receipt
            || fields.key_sha256 != command.key_sha256
            || fields.queue_deadline != command.queue_deadline
            || command.target_turn.is_some()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(())
    }
}

pub(in crate::sandbox) fn prepare_trigger(
    admission: &AgentAdmission,
    agent: &Agent,
    parent: &Sandbox,
    policy: ResourcePolicyFence,
    owner: ResourceOwner,
    ids: (AgentCommandId, AgentResponseId),
) -> Result<(TriggerFirstMessageBinding, CommandReservation), CommandLedgerError> {
    let AgentOrigin::Trigger {
        trigger_id,
        launch_id,
    } = &admission.origin
    else {
        return Err(CommandLedgerError::Invalid);
    };
    let launch_id = LaunchId(launch_id.clone());
    let actor = AgentActor::Trigger {
        subject: agent.owner.clone(),
        launch_id: launch_id.clone(),
    };
    if trigger_id.is_empty() || admission.created_by.as_ref() != Some(&actor) {
        return Err(CommandLedgerError::NotAdmissible);
    }
    let (mut binding, request) = prepare_common(
        admission,
        agent,
        parent,
        policy,
        owner,
        actor,
        AgentCommandSource {
            kind: AgentSourceKind::Trigger,
            reference: launch_id.to_string(),
        },
        format!("trigger-first:{launch_id}"),
        ids,
    )?;
    binding.set_trigger_identity(launch_id, trigger_id.clone());
    binding.require_agent(agent)?;
    Ok((binding, request))
}

#[allow(clippy::too_many_arguments)]
fn prepare_common(
    admission: &AgentAdmission,
    agent: &Agent,
    parent: &Sandbox,
    policy: ResourcePolicyFence,
    owner: ResourceOwner,
    actor: AgentActor,
    source: AgentCommandSource,
    authority_id: String,
    ids: (AgentCommandId, AgentResponseId),
) -> Result<(TriggerFirstMessageBinding, CommandReservation), CommandLedgerError> {
    let first = agent
        .conversation
        .first_message
        .as_ref()
        .ok_or(CommandLedgerError::Invalid)?;
    if first.state != FirstMessageDelivery::Queued
        || first.attempt != 0
        || first.recovery_generation != 0
        || first.common_binding.is_some()
        || first.origin_key != agent.creation_key
        || agent.conversation.active_turn.is_some()
        || agent.conversation.operation.is_some()
        || !agent.conversation.queued_messages.is_empty()
        || admission.workspace_id != agent.workspace_id
        || admission.profile != agent.profile
        || parent.id != agent.sandbox_id
        || owner
            != (ResourceOwner::Person {
                subject: agent.owner.clone(),
            })
    {
        return Err(CommandLedgerError::NotAdmissible);
    }
    let command = AgentCommand::message(first.text.clone());
    let binding_key = if source.kind == AgentSourceKind::Onboarding {
        content_digest(&("onboarding-first-v1", &source.reference, &agent.owner))
    } else {
        content_digest(&(
            source.reference.as_str(),
            agent.id.as_str(),
            agent.created_at.as_str(),
            first.origin_key.as_str(),
            first.payload_sha256.as_str(),
        ))
    }
    .map_err(|_| CommandLedgerError::Corrupt)?;
    let queue_deadline = if source.kind == AgentSourceKind::Onboarding {
        ONBOARDING_QUEUE_DEADLINE.to_owned()
    } else {
        let admitted_at =
            crate::seconds_from_rfc3339(&admission.event_at).ok_or(CommandLedgerError::Invalid)?;
        crate::rfc3339_at(
            std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(
                    admitted_at
                        .checked_add(300)
                        .ok_or(CommandLedgerError::Invalid)?,
                ),
        )
    };
    let request = CommandReservation {
        binding: None,
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: ids.0,
            agent_id: agent.id.clone(),
            owner,
            actor,
            source,
            correlation_id: binding_key.clone(),
            request_fingerprint: command
                .fingerprint()
                .map_err(|_| CommandLedgerError::Invalid)?,
            authorization: AgentAuthorizationRevision {
                replay_principal: None,
                authority_id,
                policy_revision: 1,
                grant_revision: None,
            },
            command,
        },
        key_sha256: command_key_digest(&binding_key)?,
        response_id: Some(ids.1),
        admitted_at: admission.event_at.clone(),
        queue_deadline,
        queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
        expected_agent_revision: agent.revision,
        parent: SandboxMutationGuard::capture(parent),
        policy,
        authority_deadline: None,
        admission_audit: None,
    };
    request.validate()?;
    let binding =
        TriggerFirstMessageBinding::from_retained_fields(TriggerFirstMessageBindingFields {
            schema_version: 1,
            launch_id: None,
            protocol: None,
            legacy_trigger_id: None,
            onboarding: None,
            creation_key: admission.creation_key.clone(),
            creation_fingerprint: admission
                .fingerprint()
                .map_err(|_| CommandLedgerError::Corrupt)?,
            agent_created_at: agent.created_at.clone(),
            sandbox_created_at: parent.created_at.clone(),
            profile_digest: agent.profile.digest.clone(),
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.worktree_id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            origin_key: first.origin_key.clone(),
            payload_sha256: first.payload_sha256.clone(),
            queued_at: first.queued_at.clone(),
            receipt: request
                .record(1, agent.conversation.last_seq, None)?
                .receipt,
            key_sha256: request.key_sha256.clone(),
            queue_deadline: request.queue_deadline.clone(),
        });
    Ok((binding, request))
}

pub fn is_bound_trigger_first(command: &AdmittedAgentCommand, agent: &Agent) -> bool {
    agent
        .conversation
        .first_message
        .as_ref()
        .is_some_and(|first| {
            first.state == FirstMessageDelivery::Queued
                && first.common_binding.as_ref().is_some_and(|binding| {
                    binding.require_agent(agent).is_ok() && binding.require_command(command).is_ok()
                })
        })
}
