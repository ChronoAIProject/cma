//! Classify at both creation and consumption of admitted input.
use super::acp_evidence::budget_class;
use cma_sandbox_contract::conversation::ConversationInput;

// formal: blocked — Observe the admitted conversation variant in place. | ConversationInput | budget_class reserves control capacity for cancellation and permission replies only. | admitted_context_receipt_preserves_control_capacity
pub fn control(input: &ConversationInput) -> bool {
    budget_class(
        matches!(input, ConversationInput::Cancel),
        matches!(input, ConversationInput::PermissionAnswer { .. }),
    )
}
