//! Admit a bounded detached archive group before reading records.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_rules_spec.rs");

use crate::enforcement::lower_hex;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Legacy = 1,
    Indexed = 2,
    Collection = 3,
    Bounded = 4,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures transfer_version_rule(version, allowed)
))]
pub fn transfer_version_allowed(version: Version) -> bool {
    matches!(version, Version::Legacy | Version::Indexed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures transfer_proof_rule(group_key@, source@, observation@, records, allowed)
))]
pub fn valid_transfer_proof(
    group_key: &[u8],
    source: &[u8],
    observation: &[u8],
    records: u32,
) -> bool {
    lower_hex(group_key, 64)
        && lower_hex(source, 64)
        && lower_hex(observation, 64)
        && records > 0
        && records <= 65_536
}
