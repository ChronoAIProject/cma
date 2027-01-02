use crate::sandbox::agent_io::AgentCommandPolicy as _;
use super::agent_lifecycle::startup::{MemoryStartupCommand, MemoryStartupInterruption};
use super::*;
use crate::ids::{AgentCommandId, AgentResponseId};
use crate::resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence};
use crate::sandbox::agent_io::{
    command_key_digest, command_ready_for_claim, AdmittedAgentCommand, AgentAuthorizationRevision,
    AgentCommand, AgentCommandEnvelope, AgentCommandSource, AgentSourceKind, CommandReservation,
    CommandReservationResult, TriggerExecutionProof, TriggerFirstMessageBinding,
    AGENT_IO_SCHEMA_VERSION, MAX_COMMAND_QUEUE_CAPACITY,
};
use crate::sandbox::{AgentOrigin, AgentStatus};

fn stage_bound_command(
    state: &mut State,
    admission: &AgentAdmission,
    agent: &Agent,
    ids: (AgentCommandId, AgentResponseId),
) -> Result<AdmittedAgentCommand, SandboxStoreError> {
    let parent = state
        .sandboxes
        .get(&agent.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let (owner, policy) = owner_and_policy(state, parent);
    let (mut binding, request) = match &admission.origin {
        AgentOrigin::Lifecycle { .. }
            if admission
                .created_by
                .as_ref()
                .and_then(ResourceActor::ordinary_subject)
                == Some(&agent.owner) =>
        {
            TriggerFirstMessageBinding::prepare_onboarding(
                admission, agent, parent, policy, owner, ids,
            )
        }
        AgentOrigin::Trigger { .. } => TriggerFirstMessageBinding::prepare_trigger(
            admission, agent, parent, policy, owner, ids,
        ),
        _ => return Err(SandboxStoreError::FirstMessageAttributionInvalid),
    }
    .map_err(invalid)?;
    let CommandReservationResult::Created(command) =
        super::agent_commands::reserve(state, &request).map_err(invalid)?
    else {
        return Err(SandboxStoreError::Conflict);
    };
    binding.bind_receipt(&command).map_err(invalid)?;
    let first = state
        .agents
        .get_mut(&agent.id)
        .and_then(|row| row.conversation.first_message.as_mut())
        .ok_or(SandboxStoreError::Conflict)?;
    first.common_binding = Some(binding);
    Ok(*command)
}

pub(super) fn bound_first_command_proof(
    state: &State,
    command: &AdmittedAgentCommand,
    execution: bool,
) -> Result<TriggerExecutionProof, SandboxStoreError> {
    let id = &command.receipt.envelope.command_id;
    let current = state
        .agent_commands
        .get(id)
        .ok_or(SandboxStoreError::NotFound)?;
    if pending_startup(state, current) {
        return Err(SandboxStoreError::Conflict);
    }
    let agent = state
        .agents
        .get(&command.receipt.envelope.agent_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let parent = state
        .sandboxes
        .get(&agent.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let binding = agent
        .conversation
        .first_message
        .as_ref()
        .and_then(|first| first.common_binding.as_ref())
        .ok_or(SandboxStoreError::Conflict)?;
    let now = crate::now_rfc3339();
    if execution {
        let claim = command
            .work
            .lease
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        current.require_claim(&claim.claim, &now).map_err(invalid)?;
    } else if !command_ready_for_claim(current, Some(agent), &now) {
        return Err(SandboxStoreError::Conflict);
    }
    binding.require_command(command).map_err(invalid)?;
    let (owner, policy) = owner_and_policy(state, parent);
    TriggerExecutionProof::checked_local(
        binding.clone(),
        current,
        agent.clone(),
        parent.clone(),
        owner,
        policy,
    )
    .map_err(invalid)
}

fn owner_and_policy(state: &State, parent: &Sandbox) -> (ResourceOwner, ResourcePolicyFence) {
    let policy = state.resource_policies.get(&parent.id);
    let owner = policy.map_or_else(
        || ResourceOwner::Person {
            subject: parent.owner.clone(),
        },
        |row| row.owner.clone(),
    );
    let fence = ResourcePolicyFence {
        sandbox_id: parent.id.clone(),
        sandbox_created_at: parent.created_at.clone(),
        policy_revision: policy.map_or(0, |row| row.revision),
    };
    (owner, fence)
}

fn invalid(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

pub(super) fn admit_first_command(
    state: &mut State,
    admission: &AgentAdmission,
    agent: &Agent,
) -> Result<(), SandboxStoreError> {
    let Some(first) = admission.first_message.as_ref() else {
        return Ok(());
    };
    let pending = match agent.status {
        AgentStatus::Starting => {
            let startup = state
                .agent_startup
                .get(&agent.id)
                .ok_or(SandboxStoreError::Conflict)?;
            if startup.first_command.is_some() || startup.publication.is_some() {
                return Err(SandboxStoreError::Conflict);
            }
            Some(startup.lease.as_ref().ok_or(SandboxStoreError::Conflict)?)
        }
        AgentStatus::Ready => None,
        _ => return Err(SandboxStoreError::Conflict),
    };
    let op_id = pending.map_or_else(
        || startup_operation_id(admission),
        |lease| lease.op_id.clone(),
    );
    let fence = pending.map_or(1, |lease| lease.originating_fence());
    let keys = crate::DeterministicKeyTree::new(agent.id.as_str(), &op_id, fence);
    let ids = (
        AgentCommandId(format!(
            "cmd_{}",
            keys.supervisor_operation_key("first_command")
        )),
        AgentResponseId(format!(
            "resp_{}",
            keys.supervisor_operation_key("first_response")
        )),
    );
    let command = match &admission.origin {
        AgentOrigin::Lifecycle { .. } | AgentOrigin::Trigger { .. } => {
            stage_bound_command(state, admission, agent, ids)?
        }
        _ => stage_first_command(state, admission, agent, &op_id, ids, first)?,
    };
    if agent.status == AgentStatus::Starting {
        state
            .agent_startup
            .get_mut(&agent.id)
            .expect("validated startup")
            .first_command = Some(MemoryStartupCommand {
            admission_key: admission.creation_key.clone(),
            input: first.clone(),
            record: command,
            hold: None,
            release_fence: None,
            interruption: None,
        });
    }
    Ok(())
}

pub(super) fn startup_operation_id(admission: &AgentAdmission) -> String {
    match &admission.origin {
        AgentOrigin::Lifecycle { operation_id } => operation_id.clone(),
        _ => crate::DeterministicKeyTree::ingress_scope_key(
            admission.owner.as_str(),
            "start_agent",
            &admission.creation_key,
        ),
    }
}

pub(super) fn pending_startup(state: &State, command: &AdmittedAgentCommand) -> bool {
    let envelope = &command.receipt.envelope;
    state
        .agent_startup
        .get(&envelope.agent_id)
        .filter(|startup| startup.lease.is_some())
        .and_then(|startup| startup.first_command.as_ref())
        .is_some_and(|first| {
            !command.status.is_terminal()
                && first.record.receipt.envelope.command_id == envelope.command_id
                && first.release_fence.is_none()
        })
}

pub(super) fn settle_pending_startup_for_stop(
    state: &mut State,
    agent: &mut Agent,
) -> Result<(), SandboxStoreError> {
    let Some(startup) = state.agent_startup.get_mut(&agent.id) else {
        return Ok(());
    };
    let Some(startup_lease) = &startup.lease else {
        return Ok(());
    };
    if let Some(first) = &mut startup.first_command {
        use crate::sandbox::lifecycle::MajorOpKind;
        let control = agent
            .operation_lease()
            .filter(|lease| {
                matches!(
                    lease.op_kind,
                    MajorOpKind::StopAgent | MajorOpKind::DeleteAgent
                ) && lease.op_fence > startup_lease.op_fence
                    && !lease.op_id.is_empty()
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let interruption = MemoryStartupInterruption {
            operation_id: control.op_id.clone(),
            kind: control.op_kind,
            fence: control.op_fence,
            cutoff_seq: agent.conversation.last_seq,
        };
        let receipt = &first.record.receipt;
        let id = &receipt.envelope.command_id;
        let key = (first.record.scope(), first.record.key_sha256.clone());
        let mut command = state
            .agent_commands
            .get(id)
            .cloned()
            .ok_or(SandboxStoreError::Conflict)?;
        if first.release_fence.is_some()
            || first.interruption.is_some()
            || state.agent_command_keys.get(&key) != Some(id)
            || command != first.record
            || !crate::sandbox::agent_io::queued_cancellation_eligible(&command)
            || command.work.lease.is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        command.revision = command
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        command.status = crate::sandbox::agent_io::AgentResponseStatus::Cancelled;
        command.validate().map_err(command_error)?;
        if let Some(message) = agent.conversation.first_message.as_mut() {
            if message.common_binding.is_some() {
                message
                    .fail_common_before_dispatch(agent.updated_at.clone())
                    .map_err(invalid)?;
            } else {
                agent.conversation.first_message = None;
            }
        }
        state.agent_commands.insert(id.clone(), command);
        first.interruption = Some(interruption);
    }
    startup.lease = None;
    Ok(())
}

// formal: no decision — Pass the actual task-local owner and requested Agent to cma_operation_runner::fenced_timeout::start_agent_memory::memory_startup_receiver.
pub(super) fn routed_epoch(agent_id: &AgentId, member: &str) -> Option<Option<u64>> {
    use crate::agent_ownership::{execution_authority, PROTOCOL_VERSION};
    use cma_operation_runner::{
        fenced_timeout::start_agent_memory::{memory_startup_receiver, MemoryStartupReceiver},
        ownership::OwnerIdentity,
    };
    let authority = execution_authority();
    let receiver = authority.as_ref().map(|authority| {
        let token = &authority.token;
        OwnerIdentity {
            agent_id: token.agent_id.as_str(),
            instance_id: &token.instance_id,
            epoch: token.epoch,
            protocol: token.protocol,
        }
    });
    let mut current = None;
    loop {
        match memory_startup_receiver(
            agent_id.as_str(),
            member,
            PROTOCOL_VERSION,
            receiver,
            current,
        ) {
            MemoryStartupReceiver::Unowned => return Some(None),
            MemoryStartupReceiver::ReadCurrent => {
                current = authority.as_ref().map(|authority| authority.is_current());
            }
            MemoryStartupReceiver::Current(epoch) => return Some(Some(epoch)),
            MemoryStartupReceiver::Refuse => return None,
        }
    }
}

fn stage_first_command(
    state: &mut State,
    admission: &AgentAdmission,
    agent: &Agent,
    op_id: &str,
    ids: (AgentCommandId, AgentResponseId),
    first: &crate::sandbox::FirstMessageRecord,
) -> Result<AdmittedAgentCommand, SandboxStoreError> {
    let parent = state
        .sandboxes
        .get(&agent.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let policy = state.resource_policies.get(&parent.id);
    let owner = policy.map_or_else(
        || ResourceOwner::Person {
            subject: agent.owner.clone(),
        },
        |policy| policy.owner.clone(),
    );
    let actor = admission
        .created_by
        .clone()
        .unwrap_or_else(|| ResourceActor::Human {
            subject: agent.owner.clone(),
        });
    if actor.ordinary_subject() != Some(&agent.owner) {
        return Err(SandboxStoreError::FirstMessageAttributionInvalid);
    }
    let command = AgentCommand::message(first.text.clone());
    let revision = policy.map_or(0, |value| value.revision);
    let request = CommandReservation {
        binding: None,
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: ids.0,
            agent_id: agent.id.clone(),
            owner,
            actor,
            source: AgentCommandSource {
                kind: AgentSourceKind::Api,
                reference: op_id.to_owned(),
            },
            correlation_id: op_id.to_owned(),
            request_fingerprint: command
                .fingerprint()
                .map_err(|_| SandboxStoreError::Conflict)?,
            authorization: AgentAuthorizationRevision {
                authority_id: format!("agent-startup:{op_id}"),
                policy_revision: revision.max(1),
                replay_principal: None,
                grant_revision: None,
            },
            command,
        },
        key_sha256: command_key_digest(op_id).map_err(command_error)?,
        response_id: Some(ids.1),
        admitted_at: admission.event_at.clone(),
        queue_deadline: "9999-12-31T23:59:59Z".into(),
        queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
        expected_agent_revision: agent.revision,
        parent: crate::sandbox::store::SandboxMutationGuard::capture(parent),
        policy: ResourcePolicyFence {
            sandbox_id: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            policy_revision: revision,
        },
        authority_deadline: None,
        admission_audit: None,
    };
    request.validate().map_err(command_error)?;
    let CommandReservationResult::Created(record) =
        super::agent_commands::reserve(state, &request).map_err(command_error)?
    else {
        return Err(SandboxStoreError::Conflict);
    };
    Ok(*record)
}

fn command_error(error: crate::sandbox::agent_io::CommandLedgerError) -> SandboxStoreError {
    match error {
        crate::sandbox::agent_io::CommandLedgerError::AdmissionPaused => {
            SandboxStoreError::AdmissionPaused
        }
        _ => SandboxStoreError::Corrupt(error.to_string()),
    }
}

#[cfg(test)]
mod interruption_tests;
#[cfg(test)]
pub(super) mod tests;

#[cfg(test)]
mod open_tests;
#[cfg(test)]
pub(super) use open_tests::{bind_fixture_runtime, fixture_startup_proof};
pub(super) mod open;
