//! Validate the Recorder's limits for quiet output.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_coalesce_policy_spec.rs");

// Rule — Admit a quiet-output policy of 1 through 1000 milliseconds and 1 through 128 frames, both inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures output_coalesce_policy_rule(age_ns, frames, accepted)))]
pub fn admits_output_coalesce_policy(age_ns: u128, frames: usize) -> bool {
    1_000_000 <= age_ns && age_ns <= 1_000_000_000 && 1 <= frames && frames <= 128
}

// Rule — Buffer another quiet frame only when one slot will still be available for the frame that triggers the write.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures quiet_output_has_room_rule(buffered, limit, allowed)))]
pub fn quiet_output_has_room(buffered: usize, limit: usize) -> bool {
    limit > 0 && buffered < limit - 1
}
