use super::*;
use crate::ids::{AgentCommandId, AgentResponseId};
use crate::resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence};
use crate::sandbox::agent_io::{
    command_key_digest, command_ready_for_claim, AdmittedAgentCommand, AgentAuthorizationRevision,
    AgentCommand, AgentCommandEnvelope, AgentCommandSource, AgentSourceKind, CommandReservation,
    CommandReservationResult, TriggerExecutionProof, TriggerFirstMessageBinding,
    AGENT_IO_SCHEMA_VERSION, MAX_COMMAND_QUEUE_CAPACITY,
};
use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::AgentOrigin;

fn stage_onboarding(
    state: &mut State,
    admission: &AgentAdmission,
    agent: &Agent,
    lease: &ActiveOpLease,
) -> Result<AdmittedAgentCommand, SandboxStoreError> {
    let parent = state
        .sandboxes
        .get(&agent.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let (owner, policy) = owner_and_policy(state, parent);
    let keys = lease.effect_keys(agent.id.as_str());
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
    if admission
        .created_by
        .as_ref()
        .and_then(|actor| actor.ordinary_subject())
        != Some(&agent.owner)
    {
        return Err(SandboxStoreError::FirstMessageAttributionInvalid);
    }
    let (mut binding, request) = TriggerFirstMessageBinding::prepare_onboarding(
        admission, agent, parent, policy, owner, ids,
    )
    .map_err(invalid)?;
    let CommandReservationResult::Created(command) =
        super::agent_commands::reserve(state, &request).map_err(invalid)?
    else {
        return Err(SandboxStoreError::Conflict);
    };
    binding.bind_receipt(&command).map_err(invalid)?;
    state
        .agent_commands
        .remove(&command.receipt.envelope.command_id);
    state
        .agent_command_keys
        .remove(&(request.scope(), request.key_sha256));
    let first = state
        .agents
        .get_mut(&agent.id)
        .and_then(|row| row.conversation.first_message.as_mut())
        .ok_or(SandboxStoreError::Conflict)?;
    first.common_binding = Some(binding);
    Ok(*command)
}

pub(super) fn onboarding_proof(
    state: &State,
    command: &AdmittedAgentCommand,
    execution: bool,
) -> Result<TriggerExecutionProof, SandboxStoreError> {
    let id = &command.receipt.envelope.command_id;
    let current = state
        .agent_commands
        .get(id)
        .ok_or(SandboxStoreError::NotFound)?;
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
        .filter(|binding| binding.is_onboarding())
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
    TriggerExecutionProof::checked(
        binding.clone(),
        None,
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

pub(super) fn stage_pending_command(
    state: &mut State,
    admission: &AgentAdmission,
    agent: &Agent,
) -> Result<(), SandboxStoreError> {
    let (Some(startup), Some(first)) = (
        state.agent_startup.get(&agent.id),
        admission.first_message.as_ref(),
    ) else {
        return Ok(());
    };
    if startup.publication.is_some() || startup.first_command.is_some() {
        return Ok(());
    }
    let lease = startup.lease.clone();
    let command = match &admission.origin {
        AgentOrigin::Lifecycle { .. } => stage_onboarding(state, admission, agent, &lease)?,
        _ => stage_first_command(state, admission, agent, &lease, first)?,
    };
    state
        .agent_startup
        .get_mut(&agent.id)
        .expect("retained startup")
        .first_command = Some((admission.creation_key.clone(), first.clone(), command));
    Ok(())
}

fn stage_first_command(
    state: &mut State,
    admission: &AgentAdmission,
    agent: &Agent,
    lease: &ActiveOpLease,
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
    let source = match (&admission.origin, &actor) {
        (
            AgentOrigin::Trigger { launch_id, .. },
            ResourceActor::Trigger {
                subject,
                launch_id: actor_launch,
            },
        ) if launch_id.as_str() == actor_launch.as_str() && subject == &agent.owner => {
            AgentCommandSource {
                kind: AgentSourceKind::Trigger,
                reference: launch_id.to_string(),
            }
        }
        (_, actor) if actor.ordinary_subject() == Some(&agent.owner) => AgentCommandSource {
            kind: AgentSourceKind::Api,
            reference: lease.op_id.clone(),
        },
        _ => return Err(SandboxStoreError::FirstMessageAttributionInvalid),
    };
    let keys = lease.effect_keys(agent.id.as_str());
    let command = AgentCommand::message(first.text.clone());
    let revision = policy.map_or(0, |value| value.revision);
    let request = CommandReservation {
        binding: None,
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: crate::ids::AgentCommandId(format!(
                "cmd_{}",
                keys.supervisor_operation_key("first_command")
            )),
            agent_id: agent.id.clone(),
            owner,
            actor,
            source,
            correlation_id: lease.op_id.clone(),
            request_fingerprint: command
                .fingerprint()
                .map_err(|_| SandboxStoreError::Conflict)?,
            authorization: AgentAuthorizationRevision {
                authority_id: format!("agent-startup:{}", lease.op_id),
                policy_revision: revision.max(1),
                replay_principal: None,
                grant_revision: None,
            },
            command,
        },
        key_sha256: command_key_digest(&lease.op_id).map_err(command_error)?,
        response_id: Some(crate::ids::AgentResponseId(format!(
            "resp_{}",
            keys.supervisor_operation_key("first_response")
        ))),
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
    // Keep the reserved order, but expose the command and its replay key only
    // when the same transaction publishes Ready.
    state
        .agent_commands
        .remove(&record.receipt.envelope.command_id);
    state
        .agent_command_keys
        .remove(&(request.scope(), request.key_sha256));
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
#[tokio::test]
async fn startup_admission_replays_the_pending_command_and_releases_it_on_ready() {
    assert_startup_command(None).await;
}

#[cfg(test)]
#[tokio::test]
async fn onboarding_execution_proof_retains_setup_and_task_purpose() {
    use crate::sandbox::FirstMessagePurpose;
    for purpose in [FirstMessagePurpose::Setup, FirstMessagePurpose::Task] {
        assert_startup_command(Some(purpose)).await;
    }
}

#[cfg(test)]
async fn assert_startup_command(onboarding: Option<crate::sandbox::FirstMessagePurpose>) {
    use crate::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use crate::sandbox::agent_io::{
        AgentCommandStore, AgentCommandWorkerStore, CommandClaimRequest,
    };
    use crate::sandbox::store::{
        AgentStartupPublication, AgentStartupReady, AgentWorkDiscovery, AgentWorkerStore,
        StartupWorkFilter,
    };
    use crate::sandbox::{FirstMessagePurpose, FirstMessageRecord};
    use std::time::{Duration, SystemTime};

    let store = super::agent_admission_tests::ready_store(2).await;
    let mut admission = super::agent_admission_tests::admission("memory-startup");
    admission.event_at = crate::rfc3339_at(SystemTime::now());
    if onboarding.is_some() {
        admission.origin = AgentOrigin::Lifecycle {
            operation_id: "fixture-onboarding".into(),
        };
        let digest = crate::profiles::content_digest(&admission.origin).unwrap();
        admission.creation_key = format!("lifecycle:{digest}");
        admission.created_by = Some(ResourceActor::Human {
            subject: admission.owner.clone(),
        });
    }
    let mut prompt = FirstMessageRecord::new(
        admission.creation_key.clone(),
        "Prepare a release summary",
        admission.event_at.clone(),
    )
    .unwrap();
    prompt.purpose = onboarding.or(Some(FirstMessagePurpose::Task));
    admission.first_message = Some(prompt.clone());
    let created = store.admit_agent(admission.clone()).await.unwrap();
    let agent = &created.creation().agent;
    let tree = &created.creation().worktree;
    let (_, parked_prompt, command) = store.lock().agent_startup[&agent.id]
        .first_command
        .clone()
        .unwrap();
    assert_eq!(parked_prompt, prompt);
    let replay = store.admit_agent(admission).await.unwrap();
    assert!(matches!(replay, AgentAdmissionResult::Existing(_)));
    assert_eq!(replay.creation(), created.creation());
    let now = SystemTime::now();
    let command_claim = CommandClaimRequest {
        agent_id: agent.id.clone(),
        holder: "command-worker".into(),
        now: crate::rfc3339_at(now),
        expires_at: crate::rfc3339_at(now + Duration::from_secs(5)),
    };
    let stored = store
        .get_command(&command.receipt.envelope.command_id)
        .await
        .unwrap();
    assert!(stored.is_none());
    if onboarding.is_some() {
        assert!(store.trigger_ready_for_claim(&command).await.is_err());
    }
    let pending = store
        .claim_next_command(command_claim.clone())
        .await
        .unwrap();
    assert!(pending.is_none());

    let buckets = [crate::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "memory-test",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let holds = Default::default();
    let page = store
        .due_in(
            &scope,
            now,
            None,
            1,
            AgentWorkDiscovery::new(&holds, StartupWorkFilter::All),
        )
        .await
        .unwrap();
    let claim = store
        .claim_in(&scope, &page.candidates[0], now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(claim.lease.op_fence, 1);
    assert_eq!(claim.first_command, Some(command.receipt.clone()));
    let effect_key = claim
        .lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let proof = AgentStartupReady {
        agent_id: agent.id.clone(),
        effect_key: effect_key.to_string(),
        authority_fence: 1,
        runtime_generation: 1,
        conversation_id: "fixture-conversation".into(),
        worktree_path: tree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", tree.name),
        worktree_base_commit: tree.base_commit.clone(),
    };
    let at = command_claim.now.clone();
    let published = store
        .publish_startup_ready(&claim, &proof, &at)
        .await
        .unwrap();
    assert_eq!(published, AgentStartupPublication::Committed);
    if onboarding.is_some() {
        store.trigger_ready_for_claim(&command).await.unwrap();
        assert!(store.trigger_execution_proof(&command).await.is_err());
    }
    let advanced = store
        .claim_next_command(command_claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(advanced.receipt, command.receipt);
    if let Some(purpose) = onboarding {
        let authorization = store.trigger_execution_proof(&advanced).await.unwrap();
        assert_eq!(
            authorization.binding().is_onboarding_setup(),
            purpose == FirstMessagePurpose::Setup
        );
        assert_eq!(authorization.binding().receipt(), &command.receipt);
    }
    let replayed = store
        .publish_startup_ready(&claim, &proof, &at)
        .await
        .unwrap();
    assert_eq!(replayed, AgentStartupPublication::Replayed);
}
