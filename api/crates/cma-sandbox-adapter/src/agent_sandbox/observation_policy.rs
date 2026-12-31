#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_policy_spec.rs");

// Rule — Observe promptly for the initial five seconds and reduce frequency at five and thirty seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_delay_rule(elapsed_secs, result)))]
pub fn observation_delay_millis(elapsed_secs: u64) -> u64 {
    if elapsed_secs < 5 {
        20
    } else if elapsed_secs < 30 {
        250
    } else {
        500
    }
}
