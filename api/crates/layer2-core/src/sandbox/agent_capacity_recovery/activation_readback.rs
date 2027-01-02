//! Acceptance of the current durable publication after native receiver I/O.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("activation_readback_spec.rs");

/// Keep the exact activation, or accept journal-only progress during a verified control.
#[cfg_attr(verus_keep_ghost, verus_spec(accepts =>
    ensures capacity_activation_readback_rule(exact, control, same_work, same_target, fence, current_fence, same_normalized_agent, revision, current_revision, seq, current_seq, accepts)
))]
pub fn capacity_activation_readback(
    exact: bool,
    control: bool,
    same_work: bool,
    same_target: bool,
    fence: u64,
    current_fence: u64,
    same_normalized_agent: bool,
    revision: u64,
    current_revision: u64,
    seq: u64,
    current_seq: u64,
) -> bool {
    exact
        || (control
            && same_work
            && same_target
            && fence == current_fence
            && same_normalized_agent
            && revision <= current_revision
            && seq <= current_seq)
}
