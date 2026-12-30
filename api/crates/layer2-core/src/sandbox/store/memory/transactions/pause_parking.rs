use super::super::super::pause_child::{pause_child, PauseChild};
use super::*;
use crate::sandbox::AgentStatus;
use cma_operation_runner::fenced_timeout::RollbackCause;

/// Stage only the Agents parked by this admission in the caller's candidate state.
// formal: open — Bind the fresh Pause predecessor and the exact parked Agent set to the receipt.
pub(in crate::sandbox::store::memory) fn stage_admission(
    candidate: &mut State,
    previous: &Sandbox,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let next = candidate
        .sandboxes
        .get(&previous.id)
        .ok_or(SandboxStoreError::NotFound)?;
    if (previous.status, next.status) != (SandboxStatus::Active, SandboxStatus::Pausing) {
        return Ok(());
    }
    let lease = next
        .in_flight_operation()
        .ok_or(SandboxStoreError::Conflict)?;
    previous
        .validate_operation_successor(lease, MajorOpKind::PauseSandbox)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let mut parked = Vec::new();
    let mut agents = super::super::maintenance::sandbox_agents(candidate, &previous.id)?;
    agents.sort_unstable_by(|left, right| left.id.cmp(&right.id));
    for agent in agents {
        match pause_child(
            agent.status,
            agent.owner.as_str(),
            previous.owner.as_str(),
            agent.conversation.active_turn,
            agent.conversation.turn_timeout.is_some(),
        ) {
            PauseChild::Preserve => continue,
            PauseChild::ForeignOwner => {
                return Err(SandboxStoreError::Corrupt(
                    "Pause Agent lineage differs from the parent".into(),
                ));
            }
            PauseChild::ActiveTurn => return Err(SandboxStoreError::Conflict),
            PauseChild::Park => {
                let fence = park_agent(candidate, &agent, at)?;
                parked.push((agent.id, fence));
            }
        }
    }
    record_admission(candidate, &previous.id, parked)
}

/// Record the cohort and the original retained runtime after admission has been staged.
pub(in crate::sandbox::store::memory) fn record_admission(
    candidate: &mut State,
    sandbox_id: &SandboxId,
    agents: Vec<(AgentId, u64)>,
) -> Result<(), SandboxStoreError> {
    let sandbox = candidate
        .sandboxes
        .get(sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let lease = sandbox
        .in_flight_operation()
        .filter(|lease| lease.op_kind == MajorOpKind::PauseSandbox)
        .ok_or(SandboxStoreError::Conflict)?;
    let parking = MemoryPauseParking {
        operation_id: lease.op_id.clone(),
        originating_fence: lease.originating_fence(),
        agents,
    };
    if let Some(authority) = MemoryPauseAuthority::admitted(sandbox, lease) {
        candidate
            .pause_authority
            .insert(sandbox_id.clone(), authority);
    } else {
        candidate.pause_authority.remove(sandbox_id);
    }
    candidate.pause_parking.insert(sandbox_id.clone(), parking);
    Ok(())
}

/// Preserve the existing cancellation cause when an owner command marks rollback.
// formal: open — Preserve the first stored cause for the exact owner cancellation transition.
pub(in crate::sandbox::store::memory) fn record_cancellation(
    candidate: &mut State,
    previous: &Sandbox,
    event: &SandboxEventKind,
) -> Result<(), SandboxStoreError> {
    let SandboxEventKind::PauseCancellationRequested { op_id, op_fence } = event else {
        return Ok(());
    };
    let Some(authority) = candidate.pause_authority.get_mut(&previous.id) else {
        return Ok(());
    };
    let before = authority
        .observed_lease(previous)
        .ok_or(SandboxStoreError::Conflict)?;
    let after = candidate
        .sandboxes
        .get(&previous.id)
        .and_then(|next| authority.observed_lease(next))
        .ok_or(SandboxStoreError::Conflict)?;
    if !after.confirms_rollback_of(before) || &after.op_id != op_id || after.op_fence != *op_fence {
        return Err(SandboxStoreError::Conflict);
    }
    authority.cause.get_or_insert(RollbackCause::EffectRefused);
    Ok(())
}

// formal: open — Advance the actual Agent write fence and append the exact interruption and status events.
fn park_agent(candidate: &mut State, agent: &Agent, at: &str) -> Result<u64, SandboxStoreError> {
    let last_seq =
        super::super::maintenance::newest_agent_log(candidate, agent)?.map_or(0, |entry| entry.seq);
    if last_seq != agent.conversation.last_seq {
        return Err(SandboxStoreError::SequenceConflict);
    }
    let (operation_fence, work_fence) = super::super::super::pause_fences::advance_pause_fences(
        agent.operation_fence(),
        agent.work.next_fence,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    let mut next = agent.clone();
    let mut logs = Vec::with_capacity(3);
    logs.extend(next.conversation.interrupt_active_turn());
    next.conversation.drop_unresolved_operation();
    logs.extend(
        next.conversation
            .fail_interrupted_first_message(at)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
    );
    next.conversation.turn_timeout = None;
    next.transition(AgentStatus::Paused, at.to_owned(), None)
        .map_err(|_| SandboxStoreError::Conflict)?;
    logs.push(AgentLogKind::StatusChanged {
        from: agent.status,
        to: AgentStatus::Paused,
    });
    next.work.settle(at.to_owned());
    next.work.next_fence = work_fence;
    next.hydrate_operation_fence(operation_fence);

    let entries = candidate.agent_logs.entry(agent.id.clone()).or_default();
    for kind in logs {
        next.conversation.last_seq = next
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        entries.push(AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: next.conversation.last_seq,
            appended_at: at.to_owned(),
            kind,
        });
    }
    next.validate_conversation()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if let Some(checkpoint) = candidate
        .agent_message_checkpoints
        .get(&agent.id)
        .and_then(|checkpoint| checkpoint.advance(agent, &next))
    {
        candidate
            .agent_message_checkpoints
            .insert(agent.id.clone(), checkpoint);
    }
    save_record!(candidate, agents, agent.id.clone(), agent.revision, next)?;
    append_sandbox_event(
        candidate,
        &agent.sandbox_id,
        at.to_owned(),
        SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: agent.status,
            to: AgentStatus::Paused,
        },
    )?;
    Ok(operation_fence)
}
