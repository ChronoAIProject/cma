//! Legacy callers must honor the same exact-child closure as the command ledger.
use crate::rules::{
    cleanup_check_required, legacy_cleanup_result, LegacyCleanupMutation, NewOperation,
    ObservedOperation,
};
use layer2_core::sandbox::{
    store::{AgentConversationMutation, SandboxStoreError},
    Agent, AgentLogKind, AgentOperationKind,
};
use mongodb::bson::Document;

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
    let logs_turn_start = mutation
        .agent_logs
        .iter()
        .any(|log| matches!(log, AgentLogKind::TurnStarted { .. }));
    let logs_owner_message = mutation
        .agent_logs
        .iter()
        .any(|log| matches!(log, AgentLogKind::OwnerMessage { .. }));
    legacy_cleanup_result(LegacyCleanupMutation {
        prior_operation: previous_operation,
        next_operation,
        active_turn: previous.active_turn,
        previous_queue: &previous_queue,
        next_queue: &next_queue,
        prior_first_message: previous.first_message.is_some(),
        next_first_message: next.first_message.is_some(),
        logs_turn_start,
        logs_owner_message,
    })
    .map_err(|()| SandboxStoreError::Conflict)
}
