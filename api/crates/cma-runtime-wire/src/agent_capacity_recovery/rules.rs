use super::{
    CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryRequest,
    CapacityRecoveryResult, ConfirmedAgentState, RetainedOutputBoundary,
};
use crate::{bounded_text::valid, prompt_identity::PromptIdentity, stale_turn::relay_bytes_equal};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_rules_spec.rs");

// Rule — Require the operation name of the exact Agent's original open.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures original_open_matches(operation@, agent@, accepted)))]
pub fn original_open_agrees(operation: &[u8], agent: &[u8]) -> bool {
    let prefix: &[u8] = b"agent:";
    let suffix: &[u8] = b":open:v1";
    if operation.len() < prefix.len() + suffix.len() {
        return false;
    }
    let end = operation.len() - suffix.len();
    let prefix_bytes = &operation[..prefix.len()];
    let agent_bytes = &operation[prefix.len()..end];
    let suffix_bytes = &operation[end..];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(operation@ =~= prefix_bytes@ + agent_bytes@ + suffix_bytes@);
        if operation@ == prefix@ + agent@ + suffix@ {
            assert(prefix_bytes@ =~= prefix@);
            assert(agent_bytes@ =~= agent@);
            assert(suffix_bytes@ =~= suffix@);
        }
    }
    relay_bytes_equal(prefix_bytes, prefix)
        && relay_bytes_equal(agent_bytes, agent)
        && relay_bytes_equal(suffix_bytes, suffix)
}

// Rule — Return the coordinates used to hash the admitted prompt, and none for an idle target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_prompt_coordinates(request, result)))]
pub fn prompt_coordinates(request: &CapacityRecoveryRequest) -> Option<(&String, u64, u64)> {
    match request.target.active_turn {
        Some(turn) => Some((
            &request.target.conversation_id,
            request.target.conversation_generation,
            turn,
        )),
        None => None,
    }
}

// Rule — The confirmation's echoed request must retain every requested coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_echo_matches(left, right, result)))]
pub fn request_echo_agrees(
    left: &CapacityRecoveryRequest,
    right: &CapacityRecoveryRequest,
) -> bool {
    let l = &left.target;
    let r = &right.target;
    left.operation_key.as_str() == right.operation_key.as_str()
        && left.writer_fence == right.writer_fence
        && left.challenge.as_str() == right.challenge.as_str()
        && l.sandbox_id.as_str() == r.sandbox_id.as_str()
        && l.agent_id.as_str() == r.agent_id.as_str()
        && l.runtime.0.as_str() == r.runtime.0.as_str()
        && l.boot_id.as_str() == r.boot_id.as_str()
        && l.provision_generation == r.provision_generation
        && l.home_identity.as_str() == r.home_identity.as_str()
        && l.conversation_id.as_str() == r.conversation_id.as_str()
        && l.conversation_generation == r.conversation_generation
        && l.original_open_operation.as_str() == r.original_open_operation.as_str()
        && l.original_open_sha256.as_str() == r.original_open_sha256.as_str()
        && l.active_turn == r.active_turn
}

// Rule — Confirm idle or the exact admitted prompt and a well-formed pending approval.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures recovery_state_confirms(state, prompt, accepted)))]
pub fn state_agrees(state: &ConfirmedAgentState, prompt: Option<&PromptIdentity>) -> bool {
    match (state, prompt) {
        (ConfirmedAgentState::Idle, None) => true,
        (ConfirmedAgentState::Working { prompt_id }, Some(expected)) => {
            prompt_id.as_str() == expected.as_str()
        }
        (
            ConfirmedAgentState::WaitingApproval {
                prompt_id,
                approval_id,
            },
            Some(expected),
        ) => valid(approval_id.as_str(), 512, true) && prompt_id.as_str() == expected.as_str(),
        _ => false,
    }
}

// Rule — Retained output starts exactly after the acknowledged cursor, with a bounded high-water mark.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures recovery_output_confirms(output, accepted)))]
pub fn output_agrees(output: &RetainedOutputBoundary) -> bool {
    valid(output.stream_id.as_str(), 256, true)
        && output.acknowledged_through.checked_add(1) == Some(output.first_retained)
        && output.observed_through >= output.acknowledged_through
        && output.observed_through < u64::MAX
}

// Rule — Report request identity, then native state, then the retained output boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_confirmation_result(confirmation, request, prompt, result)))]
pub fn confirm(
    confirmation: &CapacityRecoveryConfirmation,
    request: &CapacityRecoveryRequest,
    prompt: Option<&PromptIdentity>,
) -> CapacityRecoveryResult<()> {
    if request.validate().is_err() || !request_echo_agrees(&confirmation.request, request) {
        return Err(CapacityRecoveryError::IdentityConflict);
    }
    if prompt.is_some() != request.target.active_turn.is_some()
        || !state_agrees(&confirmation.native_state, prompt)
    {
        return Err(CapacityRecoveryError::StateUnconfirmed);
    }
    if !output_agrees(&confirmation.output) {
        return Err(CapacityRecoveryError::OutputUnconfirmed);
    }
    Ok(())
}

// Rule — Validate before hashing the exact admitted prompt coordinates, and return the first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recovery_hash_ready(request, hash),
    ensures recovery_confirmation_with_hash(confirmation, request, hash, result),
))]
pub fn confirm_with_prompt<'a>(
    confirmation: &CapacityRecoveryConfirmation,
    request: &'a CapacityRecoveryRequest,
    hash: impl FnOnce(&'a String, u64, u64) -> PromptIdentity,
) -> CapacityRecoveryResult<()> {
    request.validate()?;
    if !request_echo_agrees(&confirmation.request, request) {
        return Err(CapacityRecoveryError::IdentityConflict);
    }
    let prompt = match prompt_coordinates(request) {
        Some((conversation, generation, turn)) => Some(hash(conversation, generation, turn)),
        None => None,
    };
    confirm(confirmation, request, prompt.as_ref())
}
