use cma_api_rest::{
    agent_admission_rules::{
        agent_command_step, agent_lookup_before_admit, agent_receipt_step, AgentCommandStep,
        AgentReceiptStep,
    },
    idempotency_guard::IdempotencyGuard,
    IdempotencyProblem,
};
use vstd::prelude::*;

verus! {

pub fn check_agent_receipt_step(response: u8, command: u16, authority: u32) {
    let replay = IdempotencyGuard::<u8, u16, u8>::Replay(response);
    let fenced = agent_receipt_step(Ok(replay), Some(command), Some(authority));
    assert(fenced == AgentReceiptStep::Refence(response, command, authority)); // checks agent_receipt_step_rule with agent_admission_client::check_agent_receipt_step in legacy_agent_receipt_rechecks_the_original_submission

    let fresh = agent_receipt_step::<u8, u16, u8, u16, u32>(
        Ok(IdempotencyGuard::Unkeyed), Some(command), None,
    );
    let reauthorized = agent_receipt_step::<u8, u16, u8, u16, u32>(
        Err(response), Some(command), None,
    );
    let returned = agent_receipt_step::<u8, u16, u8, u16, u32>(
        Err(response), None, Some(authority),
    );
    assert(fresh == AgentReceiptStep::Continue(IdempotencyGuard::Unkeyed));
    assert(reauthorized == AgentReceiptStep::Reauthorize(response, command));
    assert(returned == AgentReceiptStep::Return(response));
}

pub fn check_agent_command_step(refusal: IdempotencyProblem, decoder: u8, command: u16) {
    let guard = IdempotencyGuard::<u8, u16, u32>::Fenced(refusal);
    let refused = agent_command_step::<_, _, _, u16, _>(guard, Err(decoder));
    assert(refused == AgentCommandStep::ReturnFence(refusal)); // checks agent_command_step_rule with agent_admission_client::check_agent_command_step in legacy_agent_decoder_cannot_overwrite_a_fenced_operation

    let guard = IdempotencyGuard::<u8, u16, u32>::Unkeyed;
    let failed = agent_command_step::<_, _, _, u16, _>(guard, Err(decoder));
    let ready = agent_command_step(
        IdempotencyGuard::<u8, u16, u32>::Unkeyed, Ok::<_, u8>(command),
    );
    assert(failed == AgentCommandStep::FinishDecodeRefusal(IdempotencyGuard::Unkeyed, decoder));
    assert(ready == AgentCommandStep::Execute(IdempotencyGuard::Unkeyed, command));
}

pub fn check_agent_lookup_before_admit(store: u8, claim: u16) {
    let expired = IdempotencyGuard::<u8, u16, u32>::Acquired {
        store, claim, replaced_expired: true,
    };
    let lookup = agent_lookup_before_admit(&expired);
    assert(lookup); // checks agent_lookup_before_admit_rule with agent_admission_client::check_agent_lookup_before_admit in legacy_agent_admission_looks_up_only_expired_replacements
    let original = IdempotencyGuard::<u8, u16, u32>::Acquired {
        store, claim, replaced_expired: false,
    };
    let unkeyed = IdempotencyGuard::<u8, u16, u32>::Unkeyed;
    let regular = agent_lookup_before_admit(&original);
    let no_key = agent_lookup_before_admit(&unkeyed);
    assert(!regular && !no_key);
}

}
