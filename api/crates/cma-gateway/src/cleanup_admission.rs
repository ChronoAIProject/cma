//! Legacy callers must honor the same exact-child closure as the command ledger.
use crate::rules::{
    cleanup_gate,
    cleanup_mutation::{
        cleanup_mutation_allowed, CleanupIntent, CleanupMutation, CleanupOperation,
    },
    CleanupGate,
};
use layer2_core::sandbox::{
    store::{AgentConversationMutation, SandboxStoreError},
    Agent, AgentLogKind, AgentOperationKind,
};
use mongodb::bson::Document;

// Proof open — Prove the correspondence between BSON marker names, ledger claim, original and next Agent fields, and each input to the verified admission rules.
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
    let next_operation = next.operation.as_ref().map(|op| CleanupOperation {
        intent: match op.intent.kind() {
            AgentOperationKind::SendMessage => CleanupIntent::SendMessage,
            _ => CleanupIntent::Control,
        },
        sequence: op.sequence,
        turn: op.turn_sequence,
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
    if !cleanup_mutation_allowed(CleanupMutation {
        previous_operation,
        next_operation,
        active_turn: previous.active_turn,
        previous_queue: &previous_queue,
        next_queue: &next_queue,
        had_first_message: previous.first_message.is_some(),
        has_first_message: next.first_message.is_some(),
        logs_turn_start,
        logs_owner_message,
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    // Runtime observations and settlements remain legal. Previously accepted
    // legacy queued inputs use their existing lifecycle delivery transaction.
    Ok(())
}
