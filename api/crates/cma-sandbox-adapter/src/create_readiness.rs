//! Classify readiness after the owned runtime Pod has started.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_readiness_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == running_member_ready_pending_rule(
        generation, observed_generation, condition_type, condition_status, runtime_started
    )
))]
pub fn running_member_ready_pending(
    generation: Option<i64>,
    observed_generation: Option<i64>,
    condition_type: Option<&str>,
    condition_status: Option<&str>,
    runtime_started: bool,
) -> bool {
    let (Some(generation), Some(observed_generation), Some(kind), Some(status)) = (
        generation,
        observed_generation,
        condition_type,
        condition_status,
    ) else {
        return false;
    };
    runtime_started
        && generation > 0
        && generation == observed_generation
        && kind == "Ready"
        && status == "False"
}
