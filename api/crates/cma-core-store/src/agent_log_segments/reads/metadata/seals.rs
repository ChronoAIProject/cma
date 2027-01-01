use crate::agent_log_reader_rules::{containing_seal, seal_neighbors, SealNeighbors};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("seals_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SealScope<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub ordinal: i64,
}

/// Qualify the decoded seal against the exact point address.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures seal_metadata_point_rule(expected, stored, result),
))]
pub fn seal_matches(expected: SealScope<'_>, stored: SealScope<'_>) -> bool {
    stored.agent == expected.agent
        && stored.incarnation == expected.incarnation
        && stored.ordinal == expected.ordinal
}

/// Admit the seal containing the source position and give its exact neighbors.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures seal_metadata_containing_rule(active, observed, first, last, sequence, result),
))]
pub fn containing_neighbors(
    active: SealScope<'_>,
    observed: SealScope<'_>,
    first: i64,
    last: i64,
    sequence: i64,
) -> Option<SealNeighbors> {
    if !containing_seal(
        observed.agent == active.agent && observed.incarnation == active.incarnation,
        first,
        last,
        observed.ordinal,
        active.ordinal,
        sequence,
    ) {
        return None;
    }
    Some(seal_neighbors(observed.ordinal, active.ordinal))
}
