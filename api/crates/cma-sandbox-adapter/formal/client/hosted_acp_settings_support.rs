use cma_sandbox_adapter::hosted_acp_settings_support::{
    cached_instruction_support, instruction_support_after_probe, InstructionSupportObservation,
};
use vstd::prelude::*;

verus! {

pub fn check_cached_instruction_support(value: u8) {
    let observed = cached_instruction_support(value);
    let enabled = cached_instruction_support(1);
    let disabled = cached_instruction_support(2);
    let unobserved = cached_instruction_support(0);
    let other = cached_instruction_support(3);
    assert(((observed == Some(true)) == (value == 1)) // checks cached_instruction_support_rule with hosted_acp_settings_support::check_cached_instruction_support in hosted_acp_settings_support::instruction_support_cache_preserves_both_confirmed_states
        && ((observed == Some(false)) == (value == 2))
        && ((observed is None) == (value != 1 && value != 2))
        && enabled == Some(true) && disabled == Some(false) && unobserved is None && other is None);
}

pub fn check_instruction_support_after_probe(observation: InstructionSupportObservation) {
    let ghost original = observation;
    let observed = instruction_support_after_probe(observation);
    let enabled = instruction_support_after_probe(
        InstructionSupportObservation::Reply { supported: Some(true), version: Some(1) },
    );
    let wrong_version = instruction_support_after_probe(
        InstructionSupportObservation::Reply { supported: Some(true), version: Some(2) },
    );
    let rejected = instruction_support_after_probe(InstructionSupportObservation::Rejected);
    let unread = instruction_support_after_probe(InstructionSupportObservation::Unavailable);
    let ghost expected = match original {
        InstructionSupportObservation::Reply { supported, version } =>
            if supported == Some(true) && version == Some(1) { (true, Some(1u8)) }
            else { (false, Some(2u8)) },
        InstructionSupportObservation::Rejected => (false, Some(2u8)),
        InstructionSupportObservation::Unavailable => (false, None),
    };
    assert(observed == expected && enabled == (true, Some(1u8)) // checks instruction_support_after_probe_rule with hosted_acp_settings_support::check_instruction_support_after_probe in hosted_acp_settings_support::instruction_probe_writes_only_the_original_cache_values
        && wrong_version == (false, Some(2u8)) && rejected == (false, Some(2u8)) && unread == (false, None));
}

}
