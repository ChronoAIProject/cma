use super::prepared_placement_rules::prepared_placement_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_sweep_owner_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ConnectionSweepOwner<'a> {
    pub placement: Option<(&'a str, &'a str)>,
    pub member: &'a str,
    pub protocol: u32,
}

/// Rule — Reconciliation can enter the acquired authority only for the
/// selected Agent and Sandbox and the original scoped member and protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures connection_sweep_owner_rule(observed, expected, valid)))]
pub fn connection_sweep_owner_matches(
    observed: ConnectionSweepOwner<'_>,
    expected: (&str, &str, &str, u32),
) -> bool {
    prepared_placement_matches(observed.placement, expected.0, expected.1)
        && observed.member == expected.2
        && observed.protocol == expected.3
}
