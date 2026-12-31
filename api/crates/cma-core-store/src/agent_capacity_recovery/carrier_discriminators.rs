//! Discriminators of the retained format-2 carrier's work, result and Open receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("carrier_discriminators_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_work_version_rule(version, allowed)))]
pub fn recovery_work_version_matches(version: Option<i32>) -> bool {
    version == Some(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_work_phase_rule(phase, allowed)))]
pub fn recovery_work_phase_matches(phase: &str) -> bool {
    phase == "admitted" || phase == "attaching" || phase == "completed" || phase == "superseded"
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_result_digest_shape_rule(bytes, allowed)))]
pub fn recovery_result_digest_size_matches(bytes: Option<usize>) -> bool {
    bytes == Some(32)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_open_step_rule(step, allowed)))]
pub fn recovery_open_step_matches(step: &str) -> bool {
    step == "open_conversation"
}
