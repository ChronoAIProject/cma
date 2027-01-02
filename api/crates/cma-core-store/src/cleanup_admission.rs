//! Legacy callers must honor the same exact-child closure as the command ledger.
use crate::rules::{
    adds_cleanup_obligation, cleanup_check_required, legacy_cleanup_result, CleanupLog,
    LegacyCleanupMutation, NewOperation, ObservedOperation,
};
use layer2_core::sandbox::{
    store::{AgentConversationMutation, SandboxStoreError},
    Agent, AgentCleanupDebt, AgentLogKind, AgentOperationKind,
};
use mongodb::bson::Document;

// formal: core — Fence retirement when any next debt lacks an exact previous match. | rules::adds_cleanup_obligation
pub fn adds_obligation(previous: &Agent, next: &Agent) -> bool {
    let previous: Vec<_> = previous
        .work
        .cleanup_debt
        .iter()
        .map(obligation_fields)
        .collect();
    let next: Vec<_> = next
        .work
        .cleanup_debt
        .iter()
        .map(obligation_fields)
        .collect();
    adds_cleanup_obligation(&previous, &next)
}

// formal: no decision — Borrow both original strings and project the fieldless effect discriminant used for exact comparison.
fn obligation_fields(debt: &AgentCleanupDebt) -> (u8, &str, &str) {
    (
        debt.effect as u8,
        debt.operation_id.as_str(),
        debt.request_sha256.as_str(),
    )
}

// formal: core — Enforce cleanup admission for the observed legacy mutation. | BSON and aggregate boundary | Read marker presence, ledger claim and typed Agent fields. | rules::legacy_cleanup_result
pub fn require(
    row: &Document,
    current: &Agent,
    mutation: &AgentConversationMutation,
) -> Result<(), SandboxStoreError> {
    let check_legacy = cleanup_check_required(
        row.contains_key("channel_reuse_cleanup_execution"),
        row.contains_key("channel_reuse_cleanup_admission"),
        mutation.command_claim.is_some(),
    )
    .map_err(|()| SandboxStoreError::Conflict)?;
    // The transaction binds any claim to the actual accepted ledger command.
    if !check_legacy {
        return Ok(());
    }
    let previous = &current.conversation;
    let next = &mutation.agent.conversation;
    let previous_operation = previous.operation.as_ref().map(|op| op.sequence);
    let next_operation = next.operation.as_ref().map(|op| ObservedOperation {
        sequence: op.sequence,
        operation: NewOperation {
            sends_message: op.intent.kind() == AgentOperationKind::SendMessage,
            turn_sequence: op.turn_sequence,
        },
    });
    let previous_queue: Vec<_> = previous
        .queued_messages
        .iter()
        .map(|msg| msg.sequence)
        .collect();
    let next_queue: Vec<_> = next
        .queued_messages
        .iter()
        .map(|msg| msg.sequence)
        .collect();
    let logs: Vec<_> = mutation
        .agent_logs
        .iter()
        .map(|log| match log {
            AgentLogKind::TurnStarted { .. } => CleanupLog::TurnStarted,
            AgentLogKind::OwnerMessage { .. } => CleanupLog::OwnerMessage,
            _ => CleanupLog::Other,
        })
        .collect();
    legacy_cleanup_result(LegacyCleanupMutation {
        prior_operation: previous_operation,
        next_operation,
        active_turn: previous.active_turn,
        previous_queue: &previous_queue,
        next_queue: &next_queue,
        prior_first_message: previous.first_message.is_some(),
        next_first_message: next.first_message.is_some(),
        logs: &logs,
    })
    .map_err(|()| SandboxStoreError::Conflict)
}
