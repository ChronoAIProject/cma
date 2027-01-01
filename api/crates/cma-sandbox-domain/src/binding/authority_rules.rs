use super::conversation_identity::{
    same_binding_conversation, BindingConversation, BindingConversationState,
};
use super::model::{same_provider_binding, BindingState, BindingWork, ProviderBinding};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_rules_spec.rs");

/// The existing unguarded records also accept a caller without a generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_generation_submission_rule(current, expected, guarded, result)))]
pub fn binding_generation_is_current(current: u64, expected: Option<u64>, guarded: bool) -> bool {
    match expected {
        Some(generation) => generation == current,
        None => !guarded,
    }
}

/// Preserve the original byte limit and exclusion of ASCII space and controls.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_credential_bytes_rule(bytes@, result)))]
pub fn binding_credential_bytes_valid(bytes: &[u8]) -> bool {
    (1..=4096).contains(&bytes.len())
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == (*byte >= 33 && *byte != 127)))]
            |byte| !byte.is_ascii_whitespace() && !byte.is_ascii_control(),
        )
}

/// A preparation proof is valid for at most seven days.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_window_rule(start, end, result)))]
pub fn binding_preparation_window_valid(start: i64, end: i64) -> bool {
    start > 0 && end > start && end - start <= 7 * 86_400
}

/// Test the supplied instant within the retained half-open interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_current_rule(start, end, now, result)))]
pub fn binding_preparation_is_current(start: i64, end: i64, now: i64) -> bool {
    start <= now && now < end
}

// Rule — Require the original state, idle work and retained environment before binding replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures binding_replacement_eligibility_rule(
        state, work, has_existing_agent, has_previous, has_environment, allowed,
    ),
))]
pub fn binding_replacement_is_eligible(
    state: &BindingState,
    work: BindingWork,
    has_existing_agent: bool,
    has_previous: bool,
    has_environment: bool,
) -> bool {
    matches!(state, BindingState::Ready | BindingState::Failed { .. })
        && matches!(work, BindingWork::Idle)
        && !has_existing_agent
        && !has_previous
        && has_environment
}

/// Admit only the current retained binding and its ready conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures retained_binding_authority_rule(expected_binding, expected_conversation, binding, conversation, accepted)))]
pub fn retained_binding_authority_matches(
    expected_binding: &ProviderBinding,
    expected_conversation: &BindingConversation,
    binding: &ProviderBinding,
    conversation: &BindingConversation,
) -> bool {
    same_provider_binding(binding, expected_binding)
        && same_binding_conversation(conversation, expected_conversation)
        && (matches!(binding.state, BindingState::Ready)
            || matches!(binding.state, BindingState::Provisioning)
                && matches!(binding.work, BindingWork::DeliverCredential))
        && matches!(conversation.state, BindingConversationState::Ready)
        && conversation.binding_id.as_str() == binding.binding_id.as_str()
        && conversation.generation == binding.generation
        && conversation.owner.as_str() == binding.owner.as_str()
        && conversation.sandbox_id.as_str() == binding.sandbox_id.as_str()
        && conversation.workspace_id.as_str() == binding.workspace_id.as_str()
}
