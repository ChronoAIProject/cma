use super::*;
use crate::sandbox::agent_io::{AdmissionReceipt, AdmittedAgentCommand, AgentResponseStatus};
use crate::sandbox::store::revive_interruption_rules::{
    revive_interruption_control, revive_interruption_plan, revive_interruption_set,
    WakeInterruption, WakeInterruptionCommand, WakeInterruptionReceipt,
};

pub(super) type Staged = Vec<(AdmittedAgentCommand, MemoryReviveCommandInterruption)>;

/// Stage the numbered wake interruptions before changing the Agent or startup row.
// formal: blocked — The locked HashMap supplies stored origins and the full opaque receipts; the pure plan covers every observed candidate before BTreeMap deduplication and staging. | lifecycle_command_origin::lifecycle_command_origin_matches | revive_interruption_rules::revive_interruption_set | revive_interruption_rules::revive_interruption_control | revive_interruption_rules::revive_interruption_plan
pub(super) fn stage(
    state: &State,
    previous_fence: u64,
    agent: &Agent,
) -> Result<Staged, AgentControlStoreError> {
    let Some(parent) = state.sandboxes.get(&agent.sandbox_id) else {
        return Ok(Vec::new());
    };
    let Some(authority) = state.revive_authority.get(&parent.id) else {
        return Ok(Vec::new());
    };
    let Some(revive) = authority.observed_lease(parent) else {
        return Ok(Vec::new());
    };
    let trigger = authority
        .trigger
        .iter()
        .map(|receipt| (&receipt.envelope.command_id, receipt));
    let origins = state
        .lifecycle_command_origins
        .iter()
        .filter(|(_, origin)| origin.matches(&parent.id, revive))
        .map(|(id, origin)| (id, &origin.receipt));
    let observed: Vec<_> = trigger.chain(origins).collect();
    let facts: Vec<_> = observed
        .iter()
        .map(|(id, receipt)| receipt_fields(id, receipt))
        .collect();
    let plan = revive_interruption_set(agent.id.as_str(), &facts)
        .map_err(|_| AgentControlStoreError::Conflict)?;

    let mut receipts = std::collections::BTreeMap::new();
    for ((id, receipt), stage) in observed.into_iter().zip(plan) {
        if stage
            && receipts
                .insert(id, receipt)
                .is_some_and(|old| old != receipt)
        {
            return Err(AgentControlStoreError::Conflict);
        }
    }
    if receipts.is_empty() {
        return Ok(Vec::new());
    }
    let control = revive_interruption_control(previous_fence, agent.operation_lease())
        .ok_or(AgentControlStoreError::Conflict)?;
    let cutoff = agent.conversation.last_seq;
    let mut staged = Vec::with_capacity(receipts.len());
    for (id, receipt) in receipts {
        let current = state
            .agent_commands
            .get(id)
            .ok_or(AgentControlStoreError::Conflict)?;
        if let Some(cancelled) = cancelled_command(current, receipt, cutoff)? {
            if state.revive_command_interruptions.contains_key(id) {
                return Err(AgentControlStoreError::Conflict);
            }
            let witness = MemoryReviveCommandInterruption {
                receipt: receipt.clone(),
                prior_revision: current.revision,
                sandbox_id: parent.id.clone(),
                revive_operation_id: revive.op_id.clone(),
                revive_originating_fence: revive.originating_fence(),
                control_operation_id: control.op_id.clone(),
                control_kind: control.op_kind,
                control_fence: control.op_fence,
                cutoff_seq: cutoff,
            };
            staged.push((cancelled, witness));
        }
    }
    Ok(staged)
}

// formal: no decision — Borrow the stored key and immutable receipt identity for selection.
fn receipt_fields<'a>(
    key: &'a crate::ids::AgentCommandId,
    receipt: &'a AdmissionReceipt,
) -> WakeInterruptionReceipt<'a> {
    WakeInterruptionReceipt {
        map_key: key.as_str(),
        command: receipt.envelope.command_id.as_str(),
        agent: receipt.envelope.agent_id.as_str(),
    }
}

// formal: blocked — The retained receipt contains the opaque Agent command envelope. The locked ledger supplies the validated record for the proved cancellation plan. | revive_interruption_rules::revive_interruption_plan
fn cancelled_command(
    current: &AdmittedAgentCommand,
    receipt: &AdmissionReceipt,
    cutoff: u64,
) -> Result<Option<AdmittedAgentCommand>, AgentControlStoreError> {
    if &current.receipt != receipt {
        return Err(AgentControlStoreError::Conflict);
    }
    current.validate().map_err(corrupt)?;
    let revision = match revive_interruption_plan(
        WakeInterruptionCommand {
            status: current.status,
            revision: current.revision,
            cursor: current.receipt.event_cursor,
            lease: current.work.lease.is_some(),
            dispatch: current.work.dispatch.is_some(),
            failure: current.work.failure.is_some(),
            observation: current.work.observation.is_some(),
        },
        cutoff,
    ) {
        WakeInterruption::PreserveCancellation => return Ok(None),
        WakeInterruption::Refuse => return Err(AgentControlStoreError::Conflict),
        WakeInterruption::RevisionOverflow => {
            return Err(AgentControlStoreError::Corrupt(
                "Revive command revision overflow".into(),
            ));
        }
        WakeInterruption::Cancel { revision } => revision,
    };
    let mut next = current.clone();
    next.status = AgentResponseStatus::Cancelled;
    next.revision = revision;
    next.validate().map_err(corrupt)?;
    Ok(Some(next))
}

// formal: no decision — Preserve the ledger diagnostic as an Agent control corruption.
fn corrupt(error: crate::sandbox::agent_io::CommandLedgerError) -> AgentControlStoreError {
    AgentControlStoreError::Corrupt(error.to_string())
}

/// The candidate has passed every fallible control and startup check.
// formal: blocked — The locked memory map writes the rule's staged cancellation and its exact retained witness. | revive_interruption_rules::revive_interruption_plan
pub(super) fn install(state: &mut State, staged: Staged) {
    for (command, witness) in staged {
        let id = command.receipt.envelope.command_id.clone();
        state.agent_commands.insert(id.clone(), command);
        state.revive_command_interruptions.insert(id, witness);
    }
}
