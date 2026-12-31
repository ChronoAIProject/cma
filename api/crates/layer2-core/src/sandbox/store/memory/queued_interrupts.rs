use crate::sandbox::agent_io::{
    AdmittedQueuedInterrupt, AgentCommand, AgentInputOrder, CommandLedgerError,
    QueuedInterruptReservation,
};
use crate::sandbox::store::InMemorySandboxStore;

pub(super) fn reserve(
    store: &InMemorySandboxStore,
    request: QueuedInterruptReservation,
) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
    request.validate()?;
    let mut state = store.lock();
    let (existing, target) = super::interrupting_messages::inspect(&state, &request.pair)?;
    if let Some(pair) = existing {
        let binding = state
            .queued_interrupts
            .get(&pair.control.binding.command_id)
            .ok_or(CommandLedgerError::IdempotencyConflict)?;
        let consumed = state
            .agent_commands
            .get(&binding.source.source_command_id)
            .ok_or(CommandLedgerError::Corrupt)?;
        let result = request.replay(pair, Some(binding.clone()), consumed.clone())?;
        request.pair.require_current_authority()?;
        return Ok(result);
    }

    let agent = state
        .domain
        .agents
        .get(&request.pair.control.command.envelope.agent_id)
        .ok_or(CommandLedgerError::NotFound)?;
    if state.agent_commands.values().any(|record| {
        record.receipt.envelope.agent_id == agent.id
            && !record.status.is_terminal()
            && record.receipt.admitted_at >= agent.created_at
            && matches!(
                record.receipt.envelope.command,
                AgentCommand::Message {
                    order: AgentInputOrder::InterruptAfterTurn { turn_sequence }, ..
                } if turn_sequence == request.pair.control.target.turn_sequence
            )
    }) {
        return Err(CommandLedgerError::Conflict);
    }
    // Free the source slot before checking capacity for both new commands.
    // The source claim stays valid if either reservation or binding fails.
    let mut candidate = state.clone();
    let consumed = candidate
        .agent_commands
        .get_mut(&request.source.source_command_id)
        .ok_or(CommandLedgerError::NotFound)?;
    let lane = candidate
        .agent_command_orders
        .get_mut(&agent.id)
        .ok_or(CommandLedgerError::Corrupt)?;
    if lane.last_order < consumed.receipt.agent_order {
        return Err(CommandLedgerError::Corrupt);
    }
    request.consume(agent, consumed, lane)?;
    let consumed = consumed.clone();
    let pair = super::interrupting_messages::stage(&mut candidate, &request.pair, &target)?;
    let result = request.bind(pair, consumed)?;
    if candidate
        .queued_interrupts
        .insert(
            result.pair.control.binding.command_id.clone(),
            result.binding.clone(),
        )
        .is_some()
    {
        return Err(CommandLedgerError::Corrupt);
    }
    request.pair.require_current_authority()?;
    *state = candidate;
    Ok(result)
}
