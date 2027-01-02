use cma_operation_runner::fenced_timeout::turn_delivery_publication::{
    turn_trigger_log, turn_trigger_projection, TurnTriggerFirstMessage, TurnTriggerOperation,
    TurnTriggerProjection, TurnTriggerState,
};

use super::TriggerExecutionAuthorization;
use crate::sandbox::{
    Agent, AgentLogKind, AgentOperationError, FirstMessageDelivery, FirstMessageFailure,
};

pub(in crate::sandbox) fn fence_first(
    authority: &TriggerExecutionAuthorization,
    current: &Agent,
    next: &mut Agent,
    claim_fence: u64,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
) -> Result<(), AgentOperationError> {
    authority
        .fence()
        .binding()
        .require_agent(current)
        .map_err(|_| AgentOperationError::Forbidden)?;
    let operation = next
        .conversation
        .operation
        .as_ref()
        .ok_or(AgentOperationError::Conflict)?;
    let first = next
        .conversation
        .first_message
        .as_mut()
        .ok_or(AgentOperationError::Conflict)?;
    first
        .fence_dispatch_for(
            operation.turn_sequence,
            operation.sequence,
            claim_fence,
            at.into(),
        )
        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
    logs.push(AgentLogKind::FirstMessageChanged {
        state: first.state,
        recovery_generation: first.recovery_generation,
    });
    Ok(())
}

// formal: blocked — Apply the matching Trigger projection to the typed first message and append its change event. | typed failure construction and first-message validation | turn_trigger_projection selects Skip, Conflict or the exact transition. turn_trigger_log checks the observed previous and resulting state after success. | store::sandbox_mongo_integration_tests::command_ledger_tests::onboarding_first_message_tests::onboarding_first_message_completes_with_its_original_receipt
pub(in crate::sandbox) fn project_delivery(
    agent: &mut Agent,
    operation_sequence: u64,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
) -> Result<(), AgentOperationError> {
    let first = agent.conversation.first_message.as_mut();
    let first_fields = first.as_ref().map(|first| TurnTriggerFirstMessage {
        common_binding: first.common_binding.is_some(),
        fence: first.fence_sequence,
        state: trigger_state(first.state),
        turn: first.turn_sequence,
    });
    let operation = agent.conversation.operation.as_ref();
    let operation_fields = operation.map(|operation| TurnTriggerOperation {
        sequence: operation.sequence,
        turn: operation.turn_sequence,
        state: operation.state.turn_delivery_state(),
    });
    let action = turn_trigger_projection(operation_sequence, first_fields, operation_fields);
    match action {
        TurnTriggerProjection::Skip => return Ok(()),
        TurnTriggerProjection::Conflict => return Err(AgentOperationError::Conflict),
        _ => {}
    }
    let first = first.expect("the Trigger projection matched the first message");
    let operation = operation.expect("the Trigger projection matched the operation");
    let previous = trigger_state(first.state);
    let detail = operation
        .failure
        .as_ref()
        .map_or("common Trigger input delivery failed", |failure| {
            failure.detail.as_str()
        });
    let result = match action {
        TurnTriggerProjection::ConfirmWrite => first.mark_write_confirmed(at.into()),
        TurnTriggerProjection::ObserveExecution => first.mark_execution_observed(at.into()),
        TurnTriggerProjection::FailBeforeWrite => first.fail(
            FirstMessageFailure::new("trigger_command_pre_write_failed", detail, false, at)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
        ),
        TurnTriggerProjection::Recover => first.require_recovery(
            FirstMessageFailure::new("trigger_command_write_ambiguous", detail, false, at)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
        ),
        TurnTriggerProjection::FailRuntimeLost => first.fail(
            FirstMessageFailure::new("trigger_command_runtime_lost", detail, false, at)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
        ),
        TurnTriggerProjection::Skip | TurnTriggerProjection::Conflict => {
            unreachable!("the Trigger projection already returned")
        }
    };
    result.map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
    if turn_trigger_log(previous, trigger_state(first.state)) {
        logs.push(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        });
    }
    Ok(())
}

fn trigger_state(state: FirstMessageDelivery) -> TurnTriggerState {
    match state {
        FirstMessageDelivery::Queued => TurnTriggerState::Queued,
        FirstMessageDelivery::DispatchFenced => TurnTriggerState::Fenced,
        FirstMessageDelivery::WriteConfirmed => TurnTriggerState::Confirmed,
        FirstMessageDelivery::ExecutionObserved => TurnTriggerState::Observed,
        FirstMessageDelivery::Completed => TurnTriggerState::Completed,
        FirstMessageDelivery::Failed => TurnTriggerState::Failed,
        FirstMessageDelivery::RecoveryRequired => TurnTriggerState::RecoveryRequired,
    }
}
