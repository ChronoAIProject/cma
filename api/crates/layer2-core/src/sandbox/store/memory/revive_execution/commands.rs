use super::*;
use crate::sandbox::agent_io::{
    AdmissionReceipt, AdmittedAgentCommand, AgentCommand, AgentResponseStatus, CommandLedgerError,
};
use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::store::revive_terminal_rules::{
    revive_cancellation_receipt_matches, revive_interruption_matches, revive_published_wake,
    CancelledWake, PublishedWake, ReviveWakeInterruption,
};

pub(super) enum ReviveCommandOutcome<'a> {
    Published(&'a str),
    RolledBack(CommandFailure),
}

/// Release only the commands parked by this exact Pause lineage.
// formal: core — Apply the verified lifecycle origin comparison to each stored command witness. | lifecycle_command_origin::lifecycle_command_origin_matches
pub(in crate::sandbox::store::memory) fn release_pause_commands(
    candidate: &mut State,
    sandbox: &SandboxId,
    lease: &ActiveOpLease,
) {
    candidate
        .lifecycle_command_origins
        .retain(|_, origin| !origin.matches(sandbox, lease));
}

// formal: blocked — Read the actual immutable origin and update its command in the existing locked candidate.
pub(in crate::sandbox::store::memory) fn settle_published_revive_commands(
    candidate: &mut State,
    previous: &Sandbox,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<(), SandboxStoreError> {
    if let Some(authority) = candidate.revive_authority.remove(&previous.id) {
        if authority.observed_lease(previous) != Some(lease) {
            return Err(SandboxStoreError::Conflict);
        }
        settle_revive_commands(
            candidate,
            previous,
            lease,
            &authority,
            ReviveCommandOutcome::Published(at),
        )?;
    }
    Ok(())
}

// formal: open — Preserve trigger priority and visit the complete matching command cohort exactly once.
pub(super) fn settle_revive_commands(
    candidate: &mut State,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    authority: &MemoryReviveAuthority,
    outcome: ReviveCommandOutcome<'_>,
) -> Result<(), SandboxStoreError> {
    let mut receipts = Vec::new();
    for (id, origin) in &candidate.lifecycle_command_origins {
        if origin.matches(&parent.id, lease) {
            if id != &origin.receipt.envelope.command_id {
                return Err(SandboxStoreError::Conflict);
            }
            receipts.push(origin.receipt.clone());
        }
    }
    receipts.sort_unstable_by(|left, right| {
        (
            &left.envelope.agent_id,
            left.agent_order,
            &left.envelope.command_id,
        )
            .cmp(&(
                &right.envelope.agent_id,
                right.agent_order,
                &right.envelope.command_id,
            ))
    });

    if let Some(trigger) = &authority.trigger {
        settle_parked_command(candidate, parent, lease, trigger, &outcome)?;
    }
    for receipt in receipts {
        if let Some(trigger) = &authority.trigger {
            if trigger.envelope.command_id == receipt.envelope.command_id {
                if trigger != &receipt {
                    return Err(SandboxStoreError::Conflict);
                }
                continue;
            }
        }
        settle_parked_command(candidate, parent, lease, &receipt, &outcome)?;
    }
    candidate
        .lifecycle_command_origins
        .retain(|_, origin| !origin.matches(&parent.id, lease));
    Ok(())
}

// formal: open — Verify the actual command receipt and preserve only an exact preexisting cancellation.
fn settle_parked_command(
    state: &mut State,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    receipt: &AdmissionReceipt,
    outcome: &ReviveCommandOutcome<'_>,
) -> Result<(), SandboxStoreError> {
    let id = &receipt.envelope.command_id;
    let current = state
        .agent_commands
        .get(id)
        .ok_or(SandboxStoreError::Conflict)?;
    if current.receipt != *receipt
        || !matches!(receipt.envelope.command, AgentCommand::Message { .. })
        || current.work.lease.is_some()
        || current.work.dispatch.is_some()
        || current.work.failure.is_some()
        || current.work.observation.is_some()
    {
        return Err(SandboxStoreError::Conflict);
    }
    if current.status == AgentResponseStatus::Cancelled {
        if let Some(interruption) = state.revive_command_interruptions.get(id) {
            let observed = ReviveWakeInterruption {
                sandbox: interruption.sandbox_id.as_str(),
                operation: &interruption.revive_operation_id,
                origin_fence: interruption.revive_originating_fence,
                prior_revision: interruption.prior_revision,
                control: &interruption.control_operation_id,
                kind: interruption.control_kind,
                fence: interruption.control_fence,
                cutoff: interruption.cutoff_seq,
            };
            if interruption.receipt != *receipt
                || !revive_interruption_matches(
                    observed,
                    parent.id.as_str(),
                    &lease.op_id,
                    lease.originating_fence(),
                    current.revision,
                    current.receipt.event_cursor,
                )
            {
                return Err(SandboxStoreError::Conflict);
            }
            current.validate().map_err(command_error)?;
            state.revive_command_interruptions.remove(id);
            return Ok(());
        }
        return validate_revive_cancellation(state, current);
    }
    if current.status != AgentResponseStatus::Queued {
        return Err(SandboxStoreError::Conflict);
    }
    current.validate().map_err(command_error)?;
    let agent = state
        .agents
        .get(&receipt.envelope.agent_id)
        .ok_or(SandboxStoreError::Conflict)?;
    if agent.sandbox_id != parent.id || agent.owner != parent.owner {
        return Err(SandboxStoreError::Conflict);
    }
    let failure = match outcome {
        ReviveCommandOutcome::Published(at) => match revive_published_wake(agent.status) {
            PublishedWake::Runnable => None,
            PublishedWake::AgentUnavailable => Some(CommandFailure {
                code: CommandFailureCode::AgentUnavailable,
                at: (*at).into(),
            }),
            PublishedWake::Refused => return Err(SandboxStoreError::Conflict),
        },
        ReviveCommandOutcome::RolledBack(failure) => Some(failure.clone()),
    };
    let mut next = current.clone();
    next.revision = next.revision.checked_add(1).ok_or_else(|| {
        SandboxStoreError::Corrupt("parked Revive command revision overflow".into())
    })?;
    if let Some(failure) = failure {
        next.status = AgentResponseStatus::Failed;
        next.work.failure = Some(failure);
    }
    next.validate().map_err(command_error)?;
    state.agent_commands.insert(id.clone(), next);
    Ok(())
}

// formal: open — Resolve the exact newer cancellation against the preceding revision and its two ledger rows.
fn validate_revive_cancellation(
    state: &State,
    cancelled: &AdmittedAgentCommand,
) -> Result<(), SandboxStoreError> {
    let wake = CancelledWake {
        command: cancelled.receipt.envelope.command_id.as_str(),
        revision: cancelled.revision,
        order: cancelled.receipt.agent_order,
    };
    for cancellation in state.queued_cancellations.values() {
        let Some(record) = state.agent_commands.get(&cancellation.command_id) else {
            continue;
        };
        if revive_cancellation_receipt_matches(
            wake,
            cancellation.target.source_command_id.as_str(),
            cancellation.target.expected_command_revision,
            record.receipt.agent_order,
        ) {
            return cancellation
                .validate_response(record, cancelled)
                .map_err(command_error);
        }
    }
    Err(SandboxStoreError::Conflict)
}

// formal: open — Map ledger corruption separately from failed write preconditions.
fn command_error(error: CommandLedgerError) -> SandboxStoreError {
    match error {
        CommandLedgerError::Corrupt => SandboxStoreError::Corrupt(error.to_string()),
        _ => SandboxStoreError::Conflict,
    }
}
