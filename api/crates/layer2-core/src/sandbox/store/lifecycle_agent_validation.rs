use std::collections::BTreeSet;

use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, AgentOperationRecord, AgentStatus, Sandbox, SandboxStatus,
};

use super::lifecycle_event_validation::validate_lifecycle_events;
use super::{
    SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope, SandboxLifecycleMutation,
    SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS,
};

pub(super) fn validate_lifecycle_agent_phase(
    current: &Sandbox,
    agents: &[(Agent, u64)],
    mutation: &SandboxLifecycleMutation,
    touched: &BTreeSet<crate::AgentId>,
) -> Result<(), SandboxStoreError> {
    let next = &mutation.sandbox;
    let admission = pause_admission(current, next);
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
            let participants = agents
                .iter()
                .filter(|(agent, _)| pauses_agent(agent.status))
                .map(|(agent, _)| agent.id.clone())
                .collect::<BTreeSet<_>>();
            if mutation.agent_scope != SandboxLifecycleAgentScope::AllLive
                || *touched != participants
                || agents
                    .iter()
                    .filter(|(agent, _)| agent.status.is_live())
                    .count()
                    > MAX_SANDBOX_LIFECYCLE_AGENTS
            {
                return Err(SandboxStoreError::Conflict);
            }
            if agents.iter().any(|(agent, _)| {
                matches!(agent.status, AgentStatus::Starting | AgentStatus::Paused)
                    && (agent.conversation.active_turn.is_some()
                        || agent.conversation.turn_timeout.is_some())
            }) {
                return Err(invalid(
                    "pause cannot park an active startup or paused turn",
                ));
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
            let expected = prepare_paused_agent(stored, &mutation.appended_at)?;
            if change.agent != expected.agent || change.logs != expected.logs {
                return Err(invalid("pause mutation is not exact"));
            }
        } else {
            if stored.work != change.agent.work || !stored.work.is_settled() {
                return Err(SandboxStoreError::Conflict);
            }
            validate_reopen(next, stored, change)?;
        }
    }
    validate_lifecycle_events(current, mutation, operation)
}

pub(super) fn pause_admission<'a>(
    current: &Sandbox,
    next: &'a Sandbox,
) -> Option<&'a ActiveOpLease> {
    next.in_flight_operation().filter(|lease| {
        lease.op_kind == MajorOpKind::PauseSandbox
            && lease.phase == OpExecPhase::Executing
            && current.status == SandboxStatus::Active
            && next.status == SandboxStatus::Pausing
            && current
                .validate_operation_successor(lease, MajorOpKind::PauseSandbox)
                .is_ok()
    })
}

fn pauses_agent(status: AgentStatus) -> bool {
    matches!(
        status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    )
}

pub(super) fn prepare_paused_agent(
    current: &Agent,
    at: &str,
) -> Result<SandboxLifecycleAgentMutation, SandboxStoreError> {
    if !pauses_agent(current.status) || current.requested_stop_reason.is_some() {
        return Err(SandboxStoreError::Conflict);
    }
    let mut agent = current.clone();
    let mut logs = Vec::with_capacity(2);
    logs.extend(agent.conversation.interrupt_active_turn());
    agent.conversation.turn_timeout = None;
    agent
        .transition(AgentStatus::Paused, at.to_owned(), None)
        .map_err(|_| SandboxStoreError::Conflict)?;
    logs.push(AgentLogKind::StatusChanged {
        from: current.status,
        to: AgentStatus::Paused,
    });
    agent.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(logs.len() as u64)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    agent.work.settle(at.to_owned());
    agent.work.next_fence = agent
        .work
        .next_fence
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    // The parent owns Pause execution. The parked Agent retains the displaced
    // writer's successor fence without an independently scheduled operation.
    let fence = i64::try_from(current.operation_fence())
        .ok()
        .and_then(|fence| fence.checked_add(1))
        .ok_or(SandboxStoreError::Conflict)?;
    agent.hydrate_operation_fence(fence as u64);
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs,
    })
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
    use crate::sandbox::lifecycle_test_support::{agent, retained_launch_home, sandbox, NOW};
    use crate::sandbox::store::SandboxMutationGuard;
    use crate::sandbox::SandboxEventKind;

    #[test]
    fn numbered_pause_requires_exact_parked_cohort_and_turn_cutoff() {
        let mut parent = sandbox();
        parent.runtime.as_mut().unwrap().provision_generation = Some(4);
        parent.lifecycle.runtime_generation_high_water = 4;
        parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
        let at_ms = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
        let lease = ActiveOpLease::successor(
            None,
            "pause-fixture".into(),
            MajorOpKind::PauseSandbox,
            "worker".into(),
            at_ms,
        )
        .unwrap();
        let mut pausing = parent.clone();
        pausing.begin_pause(NOW.into(), None, lease).unwrap();

        let mut working = agent("agt_working", "working-conversation", 2);
        working.status = AgentStatus::Working;
        working.conversation.active_turn = Some(2);
        working.hydrate_operation_lease(ActiveOpLease::successor(
            None,
            "turn-fixture".into(),
            MajorOpKind::Turn,
            "previous-worker".into(),
            at_ms,
        ));
        let mut starting = agent("agt_starting", "startup-conversation", 1);
        starting.status = AgentStatus::Starting;
        starting.ready_at = None;
        starting.conversation.conversation_id = None;
        starting.conversation.runtime_generation = None;
        let mut paused = agent("agt_paused", "paused-conversation", 1);
        paused.status = AgentStatus::Paused;
        let changed = prepare_paused_agent(&working, NOW).unwrap();
        assert_eq!(
            changed.agent.operation_fence(),
            working.operation_fence() + 1
        );
        assert!(changed.agent.operation_lease().is_none());
        assert_eq!(
            changed.logs,
            [
                AgentLogKind::TurnInterrupted { turn_sequence: 2 },
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Working,
                    to: AgentStatus::Paused
                },
            ]
        );
        let mutation = SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&parent),
            sandbox: pausing,
            agents: vec![changed],
            agent_scope: SandboxLifecycleAgentScope::AllLive,
            appended_at: NOW.into(),
            events: vec![
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Active,
                    to: SandboxStatus::Pausing,
                },
                SandboxEventKind::AgentStatusChanged {
                    agent_id: working.id.clone(),
                    from: AgentStatus::Working,
                    to: AgentStatus::Paused,
                },
            ],
        };
        let touched = BTreeSet::from([working.id.clone()]);
        let mut rows = [(working, 2), (starting, 1), (paused, 1)];
        validate_lifecycle_agent_phase(&parent, &rows, &mutation, &touched).unwrap();

        let mut wrong_fence = mutation.clone();
        wrong_fence.agents[0].agent.hydrate_operation_fence(3);
        assert!(validate_lifecycle_agent_phase(&parent, &rows, &wrong_fence, &touched).is_err());

        let mut missing_cutoff = mutation.clone();
        missing_cutoff.agents[0].logs.remove(0);
        assert!(validate_lifecycle_agent_phase(&parent, &rows, &missing_cutoff, &touched).is_err());

        let mut extra = touched.clone();
        extra.insert(rows[1].0.id.clone());
        assert!(validate_lifecycle_agent_phase(&parent, &rows, &mutation, &extra).is_err());
        assert!(
            validate_lifecycle_agent_phase(&parent, &rows, &mutation, &BTreeSet::new()).is_err()
        );

        rows[1].0.conversation.active_turn = Some(1);
        assert!(validate_lifecycle_agent_phase(&parent, &rows, &mutation, &touched).is_err());
    }
}
