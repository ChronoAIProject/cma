use layer2_core::sandbox::agent_io::TriggerExecutionAuthorization;
use crate::first_message::rules::{
    trigger_delivery, trigger_first_fence, TriggerFence, TriggerOperation, TriggerProjection,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentOperationError, FirstMessageFailure,
};

// formal: core — Carry the original Trigger operation and claim fences into the retained first message. | first_message::rules::trigger_first_fence
pub(crate) fn fence_first(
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
        .map(|operation| (operation.turn_sequence, operation.sequence));
    let fence = trigger_first_fence(operation, next.conversation.first_message.as_mut(), claim_fence)
        .ok_or(AgentOperationError::Conflict)?;
    fence
        .first
        .fence_dispatch_for(
            fence.turn_sequence,
            fence.operation_sequence,
            fence.claim_fence,
            at.into(),
        )
        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
    logs.push(AgentLogKind::FirstMessageChanged {
        state: fence.first.state,
        recovery_generation: fence.first.recovery_generation,
    });
    Ok(())
}

// formal: core — Project the original Trigger write only onto its still-pending first message. | first_message::rules::trigger_delivery
pub(crate) fn project_delivery(
    agent: &mut Agent,
    operation_sequence: u64,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
) -> Result<(), AgentOperationError> {
    let Some(first) = agent.conversation.first_message.as_mut() else {
        return Ok(());
    };
    let operation = agent.conversation.operation.as_ref();
    let delivery = trigger_delivery(
        operation_sequence,
        first.common_binding.as_ref(),
        TriggerFence { state: first.state, sequence: first.fence_sequence, turn: first.turn_sequence },
        operation.map(|record| TriggerOperation {
            delivery: record.state,
            sequence: record.sequence,
            turn: record.turn_sequence,
        }),
    );
    let previous = first.state;
    let detail = operation
        .and_then(|record| record.failure.as_ref())
        .map_or("common Trigger input delivery failed", |failure| {
            failure.detail.as_str()
        });
    let result = match delivery {
        TriggerProjection::ConfirmWrite => first.mark_write_confirmed(at.into()),
        TriggerProjection::ObserveExecution => first.mark_execution_observed(at.into()),
        TriggerProjection::FailBeforeWrite => first.fail(
            FirstMessageFailure::new("trigger_command_pre_write_failed", detail, false, at)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
        ),
        TriggerProjection::Recover => first.require_recovery(
            FirstMessageFailure::new("trigger_command_write_ambiguous", detail, false, at)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
        ),
        TriggerProjection::FailRuntimeLost => first.fail(
            FirstMessageFailure::new("trigger_command_runtime_lost", detail, false, at)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
        ),
        TriggerProjection::Ignore => return Ok(()),
        TriggerProjection::Conflict => return Err(AgentOperationError::Conflict),
    };
    result.map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
    if previous != first.state {
        logs.push(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        });
    }
    Ok(())
}
