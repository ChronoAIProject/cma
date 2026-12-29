//! Legacy callers must honor the same exact-child closure as the command ledger.
use crate::rules::{
    cleanup_allows_legacy, cleanup_gate, is_new_operation, retains_queued_inputs, CleanupGate,
    NewOperation,
};
use layer2_core::sandbox::{
    store::{AgentConversationMutation, SandboxStoreError},
    Agent, AgentLogKind, AgentOperationKind,
};
use mongodb::bson::Document;

// formal: blocked — BSON and domain conversion must preserve original queue, turn, and operation provenance before evaluating admission. | cleanup::cleanup_marker_preserves_admitted_work_and_refuses_new_work
pub fn require(
    row: &Document,
    current: &Agent,
    mutation: &AgentConversationMutation,
) -> Result<(), SandboxStoreError> {
    match cleanup_gate(
        row.contains_key("channel_reuse_cleanup_execution"),
        row.contains_key("channel_reuse_cleanup_admission"),
        mutation.command_claim.is_some(),
    ) {
        CleanupGate::Refused => return Err(SandboxStoreError::Conflict),
        // A claim is bound to the actual accepted ledger command later in the
        // same transaction. It is not accepted merely because it is present.
        CleanupGate::Proceed => return Ok(()),
        CleanupGate::CheckLegacyMutation => {}
    }
    let previous = &current.conversation;
    let next = &mutation.agent.conversation;
    let previous_operation = previous.operation.as_ref().map(|op| op.sequence);
    let new_operation = next
        .operation
        .as_ref()
        .filter(|op| is_new_operation(previous_operation, op.sequence))
        .map(|op| NewOperation {
            sends_message: op.intent.kind() == AgentOperationKind::SendMessage,
            turn_sequence: op.turn_sequence,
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
    let keeps_queue = retains_queued_inputs(&previous_queue, &next_queue);
    let adds_first_message = previous.first_message.is_none() && next.first_message.is_some();
    let logs_turn_start = mutation
        .agent_logs
        .iter()
        .any(|log| matches!(log, AgentLogKind::TurnStarted { .. }));
    let logs_owner_message = mutation
        .agent_logs
        .iter()
        .any(|log| matches!(log, AgentLogKind::OwnerMessage { .. }));
    if !cleanup_allows_legacy(
        new_operation,
        previous.active_turn,
        keeps_queue,
        adds_first_message,
        logs_turn_start,
        logs_owner_message,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    // Runtime observations and settlements remain legal. Previously accepted
    // legacy queued inputs use their existing lifecycle delivery transaction.
    Ok(())
}
