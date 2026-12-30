use super::*;
use crate::sandbox::lifecycle::OpExecPhase;
use crate::sandbox::lifecycle_test_support::NOW;
use crate::sandbox::runtime_update_lifecycle_tests::pause;
use crate::sandbox::runtime_update_test_support::native;
use crate::sandbox::AgentStatus;
use crate::sandbox::SandboxReviveCause;

pub(in crate::sandbox::store::memory) async fn reserve_message(
    store: &InMemorySandboxStore,
    sandbox: &Sandbox,
    agent: &Agent,
    key: &str,
) -> AdmissionReceipt {
    use crate::ids::{AgentCommandId, AgentResponseId};
    use crate::sandbox::agent_io::{
        command_key_digest, AgentActor, AgentAuthorizationRevision, AgentCommandEnvelope,
        AgentCommandSource, AgentCommandStore, AgentOwner, AgentSourceKind, CommandReservation,
        CommandReservationResult, AGENT_IO_SCHEMA_VERSION,
    };

    let now = std::time::SystemTime::now();
    let command = AgentCommand::message(key);
    let CommandReservationResult::Created(record) = store
        .reserve_command(CommandReservation {
            binding: None,
            authority_deadline: None,
            admission_audit: None,
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: AgentCommandId::generate(),
                agent_id: agent.id.clone(),
                owner: AgentOwner::Person {
                    subject: agent.owner.clone(),
                },
                actor: AgentActor::Human {
                    subject: agent.owner.clone(),
                },
                source: AgentCommandSource {
                    kind: AgentSourceKind::UserInterface,
                    reference: key.into(),
                },
                correlation_id: key.into(),
                request_fingerprint: command.fingerprint().unwrap(),
                authorization: AgentAuthorizationRevision {
                    replay_principal: None,
                    authority_id: "personal-owner".into(),
                    policy_revision: 1,
                    grant_revision: None,
                },
                command,
            },
            key_sha256: command_key_digest(key).unwrap(),
            response_id: Some(AgentResponseId::generate()),
            admitted_at: crate::rfc3339_at(now),
            queue_deadline: crate::rfc3339_at(now + std::time::Duration::from_secs(900)),
            queue_capacity: 4,
            expected_agent_revision: agent.revision,
            parent: SandboxMutationGuard::capture(sandbox),
            policy: crate::resource_access::ResourcePolicyFence {
                sandbox_id: sandbox.id.clone(),
                sandbox_created_at: sandbox.created_at.clone(),
                policy_revision: 0,
            },
        })
        .await
        .unwrap()
    else {
        panic!("expected a fresh message reservation");
    };
    record.receipt
}

#[tokio::test]
async fn parking_a_native_trigger_clears_only_the_matching_expired_lane_lease() {
    use super::super::super::command_revival::park_native_trigger;
    use crate::sandbox::agent_io::CommandClaimRequest;
    use std::time::{Duration, SystemTime};

    let store = InMemorySandboxStore::default();
    let mut parent = native();
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut agent = crate::sandbox::lifecycle_test_support::agent("agt_wake", "conversation", 0);
    agent.revision = 1;
    store.create_agent(agent.clone()).await.unwrap();
    let receipt = reserve_message(&store, &parent, &agent, "expired-trigger").await;
    let id = &receipt.envelope.command_id;
    let now = SystemTime::now();
    let mut candidate = store.lock().clone();
    let mut command = candidate.agent_commands[id].clone();
    assert!(candidate
        .agent_command_orders
        .get_mut(&agent.id)
        .unwrap()
        .claim(
            &mut command,
            &CommandClaimRequest {
                agent_id: agent.id.clone(),
                holder: "expired-worker".into(),
                now: crate::rfc3339_at(now - Duration::from_secs(10)),
                expires_at: crate::rfc3339_at(now - Duration::from_secs(5)),
            },
        )
        .unwrap());
    candidate.agent_commands.insert(id.clone(), command.clone());
    let mut live = candidate.clone();
    let expires = crate::rfc3339_at(now + Duration::from_secs(30));
    live.agent_commands
        .get_mut(id)
        .unwrap()
        .work
        .lease
        .as_mut()
        .unwrap()
        .expires_at = expires.clone();
    live.agent_command_orders
        .get_mut(&agent.id)
        .unwrap()
        .lease
        .as_mut()
        .unwrap()
        .expires_at = expires;
    let live_lane = live.agent_command_orders[&agent.id].clone();
    assert_eq!(
        park_native_trigger(&mut live, &receipt),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(live.agent_command_orders[&agent.id], live_lane);
    park_native_trigger(&mut candidate, &receipt).unwrap();
    let parked = &candidate.agent_commands[id];
    assert_eq!(parked.receipt, receipt);
    assert_eq!(parked.revision, command.revision + 1);
    assert!(parked.work.lease.is_none());
    assert!(candidate.agent_command_orders[&agent.id].lease.is_none());
    assert_eq!(
        candidate.agent_command_orders[&agent.id].next_fence,
        live_lane.next_fence
    );
}

#[tokio::test]
async fn revive_transfers_only_the_exact_pause_message_reservation() {
    let store = InMemorySandboxStore::default();
    let mut parent = native();
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();

    let mut agent = crate::sandbox::lifecycle_test_support::agent("agt_wake", "conversation", 0);
    agent.revision = 1;
    agent.status = AgentStatus::Paused;
    store.create_agent(agent.clone()).await.unwrap();

    let mut pausing = match store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            parent.id.clone(),
            parent.owner.clone(),
            NOW.into(),
            None,
        ))
        .await
        .unwrap()
    {
        SandboxLifecycleCommandResult::Accepted(outcome) => outcome.sandbox,
        _ => panic!("native Pause was refused"),
    };
    let waiting = reserve_message(&store, &pausing, &agent, "during-pause").await;
    let pause_lease = pausing.in_flight_operation().unwrap().clone();
    {
        let state = store.lock();
        let origin = &state.lifecycle_command_origins[&waiting.envelope.command_id];
        assert_eq!(origin.receipt, waiting);
        assert!(origin.matches(&parent.id, &pause_lease));
    }

    let guard = SandboxMutationGuard::capture(&pausing);
    pausing
        .complete_lifecycle_runtime_suspension(
            &pause_lease.owner_member,
            pause_lease.op_fence,
            NOW.into(),
        )
        .unwrap();
    store
        .commit_sandbox_lifecycle(SandboxLifecycleMutation {
            guard,
            sandbox: pausing.clone(),
            agents: Vec::new(),
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: NOW.into(),
            events: vec![SandboxEventKind::StatusChanged {
                from: SandboxStatus::Pausing,
                to: SandboxStatus::Paused,
            }],
        })
        .await
        .unwrap();
    let unrelated = reserve_message(&store, &pausing, &agent, "while-paused").await;

    let command = SandboxLifecycleCommand::revive(
        parent.id.clone(),
        parent.owner.clone(),
        NOW.into(),
        SandboxReviveCause::ExplicitRequest,
    );
    {
        let mut state = store.lock();
        let command = state
            .agent_commands
            .get_mut(&waiting.envelope.command_id)
            .unwrap();
        command.receipt.event_cursor += 1;
    }
    assert_eq!(
        store.schedule_sandbox_lifecycle(command.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(pausing));
    {
        let mut state = store.lock();
        assert!(
            state.lifecycle_command_origins[&waiting.envelope.command_id]
                .matches(&parent.id, &pause_lease)
        );
        state
            .agent_commands
            .get_mut(&waiting.envelope.command_id)
            .unwrap()
            .receipt = waiting.clone();
    }
    let SandboxLifecycleCommandResult::Accepted(outcome) =
        store.schedule_sandbox_lifecycle(command).await.unwrap()
    else {
        panic!("native Revive was refused");
    };
    let revive_lease = outcome.sandbox.in_flight_operation().unwrap();
    let direct = reserve_message(&store, &outcome.sandbox, &agent, "during-revive").await;
    let state = store.lock();
    for receipt in [&waiting, &direct] {
        let actual = &state.lifecycle_command_origins[&receipt.envelope.command_id];
        assert_eq!(&actual.receipt, receipt);
        assert!(actual.matches(&parent.id, revive_lease));
        assert!(!actual.matches(&parent.id, &pause_lease));
    }
    assert!(!state
        .lifecycle_command_origins
        .contains_key(&unrelated.envelope.command_id));
}

#[tokio::test]
async fn numbered_revive_admission_and_rollback_marker_survive_expired_takeover() {
    let store = InMemorySandboxStore::default();
    let mut parent = native();
    pause(&mut parent);
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let command = SandboxLifecycleCommand::revive(
        parent.id.clone(),
        parent.owner.clone(),
        NOW.into(),
        SandboxReviveCause::ExplicitRequest,
    );
    let SandboxLifecycleCommandResult::Accepted(first) = store
        .schedule_sandbox_lifecycle(command.clone())
        .await
        .unwrap()
    else {
        panic!("retained Revive was refused");
    };
    let admitted = store.numbered_revive_context(&parent.id).unwrap();
    assert_eq!(admitted.runtime_generation, 2);
    assert_eq!(
        admitted.quiescence_target,
        QuiescenceTarget::Allocation {
            allocation_id: parent.id.to_string(),
            claim: Some(ProviderObjectVersion {
                uid: "claim-uid".into(),
                resource_version: "1".into(),
            }),
            controller: None,
        }
    );
    assert_eq!(first.sandbox.in_flight_operation(), Some(&admitted.lease));
    assert_eq!(
        first.sandbox.lifecycle.runtime_provision,
        Some(SandboxRuntimeProvisionReservation {
            operation_id: admitted.lease.op_id.clone(),
            generation: 2,
        })
    );
    let SandboxLifecycleCommandResult::Accepted(replay) =
        store.schedule_sandbox_lifecycle(command).await.unwrap()
    else {
        panic!("retained Revive replay was refused");
    };
    assert_eq!(replay.sandbox, first.sandbox);
    assert_eq!(
        store.mark_revive_fencing_rollback(&admitted, Some(RollbackCause::CreateCredentialExpiry)),
        Err(SandboxStoreError::Conflict)
    );
    let mut wrong = admitted.clone();
    wrong.runtime_generation += 1;
    assert_eq!(
        store.mark_revive_fencing_rollback(&wrong, Some(RollbackCause::EffectRefused)),
        Ok(Confirmed::Superseded)
    );
    assert_eq!(
        store.mark_revive_fencing_rollback(&admitted, Some(RollbackCause::EffectRefused)),
        Ok(Confirmed::Applied(RollbackCause::EffectRefused))
    );
    let expired = {
        let mut state = store.lock();
        let sandbox = state.sandboxes.get_mut(&parent.id).unwrap();
        sandbox.lifecycle.op_lease.as_mut().unwrap().lease_until_ms = store_clock_ms().unwrap() - 1;
        sandbox.clone()
    };
    let mut changed = expired.clone();
    changed.name.push('x');
    assert_eq!(
        store.claim_expired_revive(&changed, "successor").unwrap(),
        NumberedReviveClaim::Superseded
    );
    let NumberedReviveClaim::Applied(successor) =
        store.claim_expired_revive(&expired, "successor").unwrap()
    else {
        panic!("the exact expired Revive was refused");
    };
    assert_eq!(successor.op_fence, admitted.lease.op_fence + 1);
    assert_eq!(
        successor.originating_fence(),
        admitted.lease.originating_fence()
    );
    assert_eq!(successor.deadline_at_ms, admitted.lease.deadline_at_ms);
    assert_eq!(successor.op_id, admitted.lease.op_id);
    assert_eq!(successor.phase, OpExecPhase::FencingRollback);
    assert_eq!(
        store.mark_revive_fencing_rollback(&admitted, Some(RollbackCause::EffectRefused)),
        Ok(Confirmed::StaleFence)
    );
    let current = store.numbered_revive_context(&parent.id).unwrap();
    assert_eq!(current.quiescence_target, admitted.quiescence_target);
    assert_eq!(current.runtime_generation, admitted.runtime_generation);
    assert_eq!(current.lease, successor);
    assert_eq!(
        store.mark_revive_fencing_rollback(&current, Some(RollbackCause::Deadline)),
        Ok(Confirmed::Replayed(RollbackCause::EffectRefused))
    );
}
