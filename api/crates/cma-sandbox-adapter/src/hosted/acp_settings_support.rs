//! Classify the retained ACP instruction capability observation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_settings_support_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstructionSupportObservation {
    Reply {
        supported: Option<bool>,
        version: Option<u64>,
    },
    Rejected,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cached_instruction_support_rule(value, result)))]
pub fn cached_instruction_support(value: u8) -> Option<bool> {
    match value {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures instruction_support_after_probe_rule(observation, result)))]
pub fn instruction_support_after_probe(observation: InstructionSupportObservation) -> (bool, Option<u8>) {
    match observation {
        InstructionSupportObservation::Reply { supported: Some(true), version: Some(1) } => {
            (true, Some(1))
        }
        InstructionSupportObservation::Reply { .. } | InstructionSupportObservation::Rejected => {
            (false, Some(2))
        }
        InstructionSupportObservation::Unavailable => (false, None),
    }
}
