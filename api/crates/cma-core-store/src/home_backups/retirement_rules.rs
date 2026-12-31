//! Qualification of the seed and retained home for schedule retirement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HomeBackupRetirementSeed {
    pub active: bool,
    pub revision: u64,
    pub next_fence: u64,
    pub has_lease: bool,
    pub has_in_flight: bool,
    pub has_last_ready_at: bool,
    pub has_last_ready_backup_id: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_retirement_seed_rule(seed, allowed)
))]
pub fn home_backup_retirement_seed_allowed(seed: HomeBackupRetirementSeed) -> bool {
    seed.active
        && seed.revision == 1
        && seed.next_fence == 1
        && !seed.has_lease
        && !seed.has_in_flight
        && !seed.has_last_ready_at
        && !seed.has_last_ready_backup_id
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HomeBackupRetirementHome<'a> {
    pub mode: &'a str,
    pub source_id: &'a str,
    pub identity: &'a str,
    pub reference: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures home_backup_retirement_home_rule(observed, expected, matches)
))]
pub fn home_backup_retirement_home_matches(
    observed: HomeBackupRetirementHome<'_>,
    expected: HomeBackupRetirementHome<'_>,
) -> bool {
    if observed.mode != expected.mode
        || observed.source_id != expected.source_id
        || observed.identity != expected.identity
    {
        return false;
    }
    match (observed.reference, expected.reference) {
        (None, None) => true,
        (Some(observed), Some(expected)) => observed == expected,
        _ => false,
    }
}
