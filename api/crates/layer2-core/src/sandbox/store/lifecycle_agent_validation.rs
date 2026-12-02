use std::collections::BTreeSet;

use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, AgentOperationRecord, AgentStatus, Sandbox, SandboxStatus,
};

use super::lifecycle_event_validation::validate_lifecycle_events;
use super::{
    SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope, SandboxLifecycleMutation,
    SandboxStoreError,
};

pub(super) fn validate_lifecycle_agent_phase(
    current: &Sandbox,
    agents: &[(Agent, u64)],
    mutation: &SandboxLifecycleMutation,
    touched: &BTreeSet<crate::AgentId>,
) -> Result<(), SandboxStoreError> {
    let next = &mutation.sandbox;
    let admission = next.in_flight_operation().filter(|lease| {
        lease.op_kind == MajorOpKind::PauseSandbox
            && lease.phase == OpExecPhase::Executing
            && current.status == SandboxStatus::Active
            && current
                .validate_operation_successor(lease, MajorOpKind::PauseSandbox)
                .is_ok()
    });
    let publication = current.in_flight_operation().filter(|lease| {
        matches!(
            lease.op_kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        ) && lease.phase == OpExecPhase::Executing
            && next.status == SandboxStatus::Active
            && next.operation_lease() == Some(lease)
    });
    let operation = admission.or(publication).map(|lease| lease.op_kind);
    match operation {
        Some(MajorOpKind::PauseSandbox) => {
            let live = agents
                .iter()
                .filter(|(agent, _)| agent.status.is_live())
                .map(|(agent, _)| agent.id.clone())
                .collect::<BTreeSet<_>>();
            if mutation.agent_scope != SandboxLifecycleAgentScope::AllLive || *touched != live {
                return Err(invalid("pause requires the exact live Agent set"));
            }
        }
        Some(_) => {
            let participants = agents
                .iter()
                .filter(|(agent, _)| current.restores_agent(agent))
                .map(|(agent, _)| agent.id.clone())
                .collect::<BTreeSet<_>>();
            if mutation.agent_scope == SandboxLifecycleAgentScope::Touched
                || *touched != participants
            {
                return Err(invalid("reopen requires the exact retained Agent set"));
            }
        }
        None => {
            if mutation.agent_scope != SandboxLifecycleAgentScope::Touched || !touched.is_empty() {
                return Err(invalid("sandbox-only lifecycle mutation changed Agents"));
            }
            if next.status == SandboxStatus::Active
                && current.status == SandboxStatus::Pausing
                && agents
                    .iter()
                    .any(|(agent, _)| agent.status == AgentStatus::Paused)
            {
                return Err(invalid("pause cancellation left parked Agents"));
            }
        }
    }

    for change in &mutation.agents {
        let stored = agents
            .iter()
            .find_map(|(agent, _)| (agent.id == change.agent.id).then_some(agent))
            .ok_or(SandboxStoreError::NotFound)?;
        if stored.conversation.settings != change.agent.conversation.settings {
            return Err(invalid(
                "lifecycle cannot change owner conversation settings",
            ));
        }
        if operation == Some(MajorOpKind::PauseSandbox) {
            validate_pause(stored, change)?;
        } else {
            validate_reopen(next, stored, change)?;
        }
    }
    validate_lifecycle_events(current, mutation, operation)
}

fn validate_pause(
    current: &Agent,
    change: &SandboxLifecycleAgentMutation,
) -> Result<(), SandboxStoreError> {
    let next = &change.agent;
    let mut expected = current.conversation.clone();
    let mut logs = Vec::with_capacity(2);
    logs.extend(expected.interrupt_active_turn());
    expected.turn_timeout = None;
    expected.last_seq = next.conversation.last_seq;
    if current.status != AgentStatus::Paused {
        logs.push(AgentLogKind::StatusChanged {
            from: current.status,
            to: AgentStatus::Paused,
        });
    }
    if next.status != AgentStatus::Paused || next.conversation != expected || change.logs != logs {
        return Err(invalid("pause mutation is not exact"));
    }
    Ok(())
}

fn validate_reopen(
    sandbox: &Sandbox,
    current: &Agent,
    change: &SandboxLifecycleAgentMutation,
) -> Result<(), SandboxStoreError> {
    let next = &change.agent;
    if next.status == AgentStatus::Failed {
        let mut expected = current.conversation.clone();
        expected.last_seq = next.conversation.last_seq;
        if current.status != AgentStatus::Paused
            || current.conversation.active_turn.is_some()
            || blocking_operation(current)
            || next.failure.is_none()
            || next.conversation != expected
            || change.logs
                != [AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: AgentStatus::Failed,
                }]
        {
            return Err(invalid("failed reopen does not preserve Agent lineage"));
        }
        return Ok(());
    }
    let Some(generation) = next.conversation.runtime_generation else {
        return Err(invalid("conversation reopen has no runtime generation"));
    };
    let expected_logs = vec![
        AgentLogKind::ConversationOpened {
            conversation_id: next
                .conversation
                .conversation_id
                .clone()
                .ok_or_else(|| invalid("conversation reopen has no identity"))?,
            runtime_generation: generation,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        },
    ];
    if sandbox
        .runtime
        .as_ref()
        .and_then(|binding| binding.provision_generation)
        != Some(generation)
        || current.status != AgentStatus::Paused
        || current.conversation.active_turn.is_some()
        || blocking_operation(current)
        || next.status != AgentStatus::Ready
        || current.conversation.conversation_id != next.conversation.conversation_id
        || current
            .conversation
            .runtime_generation
            .is_none_or(|current| generation <= current)
        || current.conversation.first_message != next.conversation.first_message
        || current.conversation.active_turn != next.conversation.active_turn
        || current.conversation.operation != next.conversation.operation
        || current.conversation.queued_messages != next.conversation.queued_messages
        || change.logs != expected_logs
    {
        return Err(invalid("conversation-reopen mutation is not exact"));
    }
    Ok(())
}

fn blocking_operation(agent: &Agent) -> bool {
    agent
        .conversation
        .operation
        .as_ref()
        .is_some_and(AgentOperationRecord::blocks_dispatch)
}

const fn invalid(detail: &'static str) -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction(detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_execution_tests::seed_revive;
    use crate::sandbox::lifecycle_test_support::{agent, NOW};
    use crate::sandbox::runtime_update_test_support::native;
    use crate::sandbox::store::{validate_lifecycle_mutation, SandboxMutationGuard};
    use crate::sandbox::{SandboxEventKind, SandboxReviveCause, TypedFailure};

    #[test]
    fn mixed_retained_reopen_requires_exact_custody_and_child_projections() {
        const AT: &str = "2026-09-05T00:30:02Z";
        let mut current = native();
        seed_revive(&mut current, SandboxReviveCause::ExplicitRequest);
        let lease = current.in_flight_operation().unwrap().clone();
        let generation = current
            .reserve_lifecycle_runtime_generation(
                2,
                &lease.owner_member,
                lease.op_fence,
                NOW.into(),
            )
            .unwrap();
        let mut binding = (**current.lifecycle.suspended_runtime.as_ref().unwrap()).clone();
        binding.provision_generation = Some(generation);
        binding.boot_id = Some("c".repeat(32));
        binding.bound_at = AT.into();
        let mut sandbox = current.clone();
        sandbox
            .publish_same_image_revival(&lease, binding, AT.into())
            .unwrap();

        let agents = [
            ("agt_refused", "conversation-refused"),
            ("agt_ready", "conversation-ready"),
        ]
        .map(|(id, conversation)| {
            let mut parked = agent(id, conversation, 3);
            parked
                .transition(AgentStatus::Paused, NOW.into(), None)
                .unwrap();
            parked.conversation.runtime_generation = Some(1);
            (parked, 3)
        });
        let mut events = vec![
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Active,
            },
            SandboxEventKind::Revived,
        ];
        let changes = agents
            .iter()
            .zip([AgentStatus::Failed, AgentStatus::Ready])
            .map(|((stored, _), status)| {
                let mut next = stored.clone();
                let mut logs = Vec::new();
                if status == AgentStatus::Failed {
                    next.status = status;
                    next.revision += 1;
                    next.updated_at = AT.into();
                    next.failure = Some(TypedFailure {
                        class: "reopen_refused".into(),
                        detail: "conversation could not reopen".into(),
                    });
                } else {
                    next.conversation.runtime_generation = Some(generation);
                    next.transition(status, AT.into(), None).unwrap();
                    logs.push(AgentLogKind::ConversationOpened {
                        conversation_id: next.conversation.conversation_id.clone().unwrap(),
                        runtime_generation: generation,
                    });
                }
                logs.push(AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: status,
                });
                next.conversation.last_seq += logs.len() as u64;
                events.push(SandboxEventKind::AgentStatusChanged {
                    agent_id: next.id.clone(),
                    from: AgentStatus::Paused,
                    to: status,
                });
                SandboxLifecycleAgentMutation {
                    expected_revision: stored.revision,
                    agent: next,
                    logs,
                }
            })
            .collect();
        let valid = SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&current),
            sandbox,
            agents: changes,
            agent_scope: SandboxLifecycleAgentScope::RestoreParticipants,
            appended_at: AT.into(),
            events,
        };
        validate_lifecycle_mutation(&current, &agents, &valid).unwrap();

        let mut displaced = current.clone();
        let replacement = lease
            .take_over("replacement".into(), lease.lease_until_ms)
            .unwrap();
        displaced.hydrate_operation_lease(Some(replacement.clone()));
        assert_eq!(
            validate_lifecycle_mutation(&displaced, &agents, &valid),
            Err(SandboxStoreError::Conflict)
        );

        let mut wrong_successor = valid.clone();
        wrong_successor
            .sandbox
            .hydrate_operation_lease(Some(replacement));
        assert!(validate_lifecycle_mutation(&current, &agents, &wrong_successor).is_err());

        let mut changed_identity = valid.clone();
        changed_identity.agents[0].agent.title = Some("different title".into());
        assert_eq!(
            validate_lifecycle_mutation(&current, &agents, &changed_identity),
            Err(SandboxStoreError::Conflict)
        );

        let mut changed_conversation = valid;
        changed_conversation.agents[0]
            .agent
            .conversation
            .runtime_generation = Some(generation);
        assert!(matches!(
            validate_lifecycle_mutation(&current, &agents, &changed_conversation),
            Err(SandboxStoreError::InvalidTransaction(_))
        ));
    }
}
