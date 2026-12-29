#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outcome_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == phase_success_rule(outcome)))]
pub fn counts_as_success(outcome: &str) -> bool {
    outcome == "ok" || outcome == "idle" || outcome == "attempted"
}
