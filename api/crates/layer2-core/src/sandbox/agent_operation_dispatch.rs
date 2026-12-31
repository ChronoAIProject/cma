//! Shared constructors used by the Agent operation coordinator and the store.

use super::{
    Agent, AgentLogKind, AgentOperationError, AgentOperationIntent, AgentRuntimeTarget,
};

pub fn new_operation(
    sequence: u64,
    target: &AgentRuntimeTarget,
    turn_sequence: u64,
    intent: AgentOperationIntent,
    at: &str,
) -> Result<super::AgentOperationRecord, AgentOperationError> {
    super::AgentOperationRecord::new(
        sequence,
        target.runtime_generation,
        turn_sequence,
        intent,
        at.to_owned(),
    )
    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))
}

pub fn operation_log(
    agent: &Agent,
    sequence: u64,
) -> Result<AgentLogKind, AgentOperationError> {
    let operation = agent
        .conversation
        .operation
        .as_ref()
        .filter(|operation| operation.sequence == sequence)
        .ok_or_else(|| AgentOperationError::Corrupt("operation fence is absent".into()))?;
    Ok(AgentLogKind::OperationDeliveryChanged {
        operation_sequence: sequence,
        operation: operation.intent.kind(),
        state: operation.state,
    })
}
