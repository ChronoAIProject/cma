use super::super::super::pause_authority::{
    pause_admission_lease, pause_claim_lease, PauseAdmissionLease,
};
use super::super::super::pause_child::{pause_child_plan, PauseChild, PauseChildRecord};
use super::super::super::pause_fences::{
    pause_parking_guard, pause_parking_status, PauseParkingGuard,
};
use super::super::super::pause_marker::pause_cancellation_for_leases;
use super::*;

/// Stage only the Agents parked by this admission in the caller's candidate state.
// formal: core — Validate the exact admitted lease, read and order the checked parent roster, then stage in rule order and record only successful writes. | sandbox::store::pause_child::pause_child_plan
pub(in crate::sandbox::store::memory) fn stage_admission(
    candidate: &mut State,
    previous: &Sandbox,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let next = candidate
        .sandboxes
        .get(&previous.id)
        .ok_or(SandboxStoreError::NotFound)?;
    let lease = match pause_admission_lease(previous.status, next.status, next.operation_lease()) {
        PauseAdmissionLease::Unchanged => return Ok(()),
        PauseAdmissionLease::Missing => return Err(SandboxStoreError::Conflict),
        PauseAdmissionLease::Park(lease) => lease,
    };
    previous
        .validate_operation_successor(lease, MajorOpKind::PauseSandbox)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let mut parked = Vec::new();
    let mut agents = super::super::maintenance::sandbox_agents(candidate, &previous.id)?;
    agents.sort_unstable_by(|left, right| left.id.cmp(&right.id));
    let records = agents
        .iter()
        .map(|agent| PauseChildRecord {
            status: agent.status,
            owner: agent.owner.as_str(),
            turn: agent.conversation.active_turn,
            timeout_present: agent.conversation.turn_timeout.is_some(),
            row: agent,
        })
        .collect::<Vec<_>>();
    for step in pause_child_plan(&records, previous.owner.as_str()) {
        match step.action {
            PauseChild::Preserve => continue,
            PauseChild::ForeignOwner => {
                return Err(SandboxStoreError::Corrupt(
                    "Pause Agent lineage differs from the parent".into(),
                ));
            }
            PauseChild::ActiveTurn => return Err(SandboxStoreError::Conflict),
            PauseChild::Park => {
                parked.push(park_agent(candidate, step.row, at)?);
            }
        }
    }
    record_admission(candidate, &previous.id, parked)
}

/// Record the cohort and the original retained runtime after admission has been staged.
// formal: core — Borrow the actual admitted Pause lease and store its operation ID, original fence and supplied cohort. | sandbox::store::pause_authority::pause_claim_lease
pub(in crate::sandbox::store::memory) fn record_admission(
    candidate: &mut State,
    sandbox_id: &SandboxId,
    agents: Vec<(AgentId, u64)>,
) -> Result<(), SandboxStoreError> {
    let sandbox = candidate
        .sandboxes
        .get(sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let lease = pause_claim_lease(sandbox.status, sandbox.operation_lease())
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

/// Borrow only the original owner-command cancellation event.
// formal: blocked — Preserve the original SandboxEventKind discriminant and borrow its exact operation and fence. | SandboxEventKind Serde event variants carry opaque application payloads | Only PauseCancellationRequested projects a pair. RecoveryPauseCancelled and every other event are absent. | sandbox::store::memory::lifecycle_command_tests::owner_cancellation_records_the_same_cause_for_the_numbered_pause_reader
fn pause_requested_cancellation_event(event: &SandboxEventKind) -> Option<(&str, u64)> {
    match event {
        SandboxEventKind::PauseCancellationRequested { op_id, op_fence } => {
            Some((op_id.as_str(), *op_fence))
        }
        SandboxEventKind::Created
        | SandboxEventKind::StatusChanged { .. }
        | SandboxEventKind::WorkspaceCreated { .. }
        | SandboxEventKind::WorkspaceReady { .. }
        | SandboxEventKind::WorkspaceFailed { .. }
        | SandboxEventKind::WorkspaceRemoved { .. }
        | SandboxEventKind::WorktreeCreated { .. }
        | SandboxEventKind::WorktreeRemoved { .. }
        | SandboxEventKind::AgentCreated { .. }
        | SandboxEventKind::AgentStatusChanged { .. }
        | SandboxEventKind::AgentDeleted { .. }
        | SandboxEventKind::CredentialChanged { .. }
        | SandboxEventKind::CredentialRenewalApprovalRequired { .. }
        | SandboxEventKind::ServiceAccessGranted { .. }
        | SandboxEventKind::ServiceAccessRevised { .. }
        | SandboxEventKind::RuntimeRecoveryAdmitted { .. }
        | SandboxEventKind::RuntimeRecoveryQuiesced { .. }
        | SandboxEventKind::RecoveryPauseCancelled { .. }
        | SandboxEventKind::Revived
        | SandboxEventKind::HomeRestored { .. }
        | SandboxEventKind::Rotated { .. }
        | SandboxEventKind::Failed { .. }
        | SandboxEventKind::Historical(_) => None,
    }
}

/// Preserve the existing cancellation cause when an owner command marks rollback.
// formal: core — Apply the checked cancellation only to the actual pre-write and staged leases named by the event, keeping the stored cause on refusal. | sandbox::store::pause_marker::pause_cancellation_for_leases
pub(in crate::sandbox::store::memory) fn record_cancellation(
    candidate: &mut State,
    previous: &Sandbox,
    event: &SandboxEventKind,
) -> Result<(), SandboxStoreError> {
    let Some(event) = pause_requested_cancellation_event(event) else {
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
    authority.cause = Some(
        pause_cancellation_for_leases(before, after, event, authority.cause)
            .ok_or(SandboxStoreError::Conflict)?,
    );
    Ok(())
}

// formal: core — Check the actual journal tail before both fences, then publish the checked append and the same Paused transition in both journals. | sandbox::store::pause_fences::pause_parking_guard
fn park_agent(
    candidate: &mut State,
    agent: &Agent,
    at: &str,
) -> Result<(AgentId, u64), SandboxStoreError> {
    use super::super::super::lifecycle_write::{lifecycle_agent_revision, LifecycleWriteRefusal};
    use super::super::super::pause_logs::{pause_log_append, pause_log_order};

    let observed =
        super::super::maintenance::newest_agent_log(candidate, agent)?.map(|entry| entry.seq);
    let (tail, operation_fence, work_fence) = match pause_parking_guard(
        observed,
        agent.conversation.last_seq,
        agent.operation_fence(),
        agent.work.next_fence,
    ) {
        PauseParkingGuard::TailMismatch => return Err(SandboxStoreError::SequenceConflict),
        PauseParkingGuard::FenceOverflow => return Err(SandboxStoreError::Conflict),
        PauseParkingGuard::Stage {
            tail,
            operation_fence,
            work_fence,
        } => (tail, operation_fence, work_fence),
    };
    let (from, to) = pause_parking_status(agent.status);
    let mut next = agent.clone();
    let interrupted = next.conversation.interrupt_active_turn();
    next.conversation.drop_unresolved_operation();
    let first_message = next
        .conversation
        .fail_interrupted_first_message(at)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    next.conversation.turn_timeout = None;
    next.transition(to, at.to_owned(), None)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let logs = pause_log_order(
        interrupted,
        first_message,
        AgentLogKind::StatusChanged { from, to },
    );
    next.work.settle(at.to_owned());
    next.work.next_fence = work_fence;
    next.hydrate_operation_fence(operation_fence);

    let append = pause_log_append(tail, &logs).ok_or(SandboxStoreError::SequenceConflict)?;
    next.conversation.last_seq = append.last_sequence;
    let entries = candidate.agent_logs.entry(agent.id.clone()).or_default();
    for entry in append.entries {
        entries.push(AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: entry.sequence,
            appended_at: at.to_owned(),
            kind: entry.event.clone(),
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
    lifecycle_agent_revision(
        candidate.agents.get(&agent.id).map(|row| row.revision),
        agent.revision,
        next.revision,
    )
    .map_err(|refusal| match refusal {
        LifecycleWriteRefusal::Missing => SandboxStoreError::NotFound,
        LifecycleWriteRefusal::Conflict => SandboxStoreError::Conflict,
    })?;
    let parked = (next.id.clone(), next.operation_fence());
    candidate.agents.insert(agent.id.clone(), next);
    append_sandbox_event(
        candidate,
        &agent.sandbox_id,
        at.to_owned(),
        SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from,
            to,
        },
    )?;
    Ok(parked)
}
