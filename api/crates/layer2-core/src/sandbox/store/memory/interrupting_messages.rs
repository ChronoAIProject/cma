use crate::sandbox::agent_io::{
    validate_command_reservation_policy, AdmittedAgentCommand, AdmittedInterruptingMessage,
    CommandLedgerError, CommandReservationResult, InterruptingMessageReservation,
};
use crate::sandbox::store::{InMemorySandboxStore, State};

pub(super) fn reserve(
    store: &InMemorySandboxStore,
    request: InterruptingMessageReservation,
) -> Result<AdmittedInterruptingMessage, CommandLedgerError> {
    request.validate()?;
    let mut state = store.lock();
    let (existing, target) = inspect(&state, &request)?;
    if let Some(existing) = existing {
        if state
            .queued_interrupts
            .contains_key(&existing.control.binding.command_id)
        {
            return Err(CommandLedgerError::IdempotencyConflict);
        }
        return Ok(existing);
    }
    let mut candidate = state.clone();
    let result = stage(&mut candidate, &request, &target)?;
    request.require_current_authority()?;
    *state = candidate;
    Ok(result)
}

pub(super) fn inspect(
    state: &State,
    request: &InterruptingMessageReservation,
) -> Result<(Option<AdmittedInterruptingMessage>, AdmittedAgentCommand), CommandLedgerError> {
    let control_key = (
        request.control.command.scope(),
        request.control.command.key_sha256.clone(),
    );
    let message_key = (request.message.scope(), request.message.key_sha256.clone());
    let existing = match (
        state.agent_command_keys.get(&control_key),
        state.agent_command_keys.get(&message_key),
    ) {
        (Some(control), Some(message)) => Some(
            request.replay_records(
                state
                    .agent_commands
                    .get(control)
                    .cloned()
                    .ok_or(CommandLedgerError::Corrupt)?,
                state.targeted_controls.get(control).cloned(),
                state
                    .agent_commands
                    .get(message)
                    .cloned()
                    .ok_or(CommandLedgerError::Corrupt)?,
            )?,
        ),
        (None, None) => None,
        _ => return Err(CommandLedgerError::IdempotencyConflict),
    };
    let agent = state
        .domain
        .agents
        .get(&request.control.command.envelope.agent_id)
        .ok_or(CommandLedgerError::NotFound)?;
    let parent = state
        .domain
        .sandboxes
        .get(&agent.sandbox_id)
        .ok_or(CommandLedgerError::NotFound)?;
    request.validate_current(agent, parent)?;
    for reservation in [&request.control.command, &request.message] {
        super::bindings::require_conversation_authority(state, reservation.binding.as_ref())
            .map_err(|_| CommandLedgerError::Conflict)?;
        validate_command_reservation_policy(
            reservation,
            parent,
            state.resource_policies.get(&parent.id),
        )?;
    }
    let source = super::targeted_controls::response(state, &request.control)?;
    if let Some(existing) = &existing {
        request.control.validate_source(agent, &source)?;
        existing
            .control
            .binding
            .validate_response(&existing.control.record, &source)?;
        request.require_current_authority()?;
    } else {
        request.control.validate_target(agent, &source)?;
    }
    Ok((existing, source))
}

pub(super) fn stage(
    candidate: &mut State,
    request: &InterruptingMessageReservation,
    source: &AdmittedAgentCommand,
) -> Result<AdmittedInterruptingMessage, CommandLedgerError> {
    let control = super::targeted_controls::stage(candidate, &request.control, source)?;
    let CommandReservationResult::Created(message) =
        super::agent_commands::reserve(candidate, &request.message)?
    else {
        return Err(CommandLedgerError::IdempotencyConflict);
    };
    request.replay(control, *message)
}
