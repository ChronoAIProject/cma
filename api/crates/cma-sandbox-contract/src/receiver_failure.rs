//! Match the current owner to the receiver that supplied a retirement refusal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_failure_spec.rs");

// Rule — Admit a retirement refusal only for the owner with identical protocol, agent, holder and epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == retirement_capture_matches_owner_rule(active, observed),
))]
pub fn retirement_capture_matches_owner(
    active: (u32, &str, &str, u64),
    observed: (u32, &str, &str, u64),
) -> bool {
    active.0 == observed.0
        && active.1 == observed.1
        && active.2 == observed.2
        && active.3 == observed.3
}
