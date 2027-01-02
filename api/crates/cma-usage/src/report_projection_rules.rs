//! Select live evidence and count report coverage without changing source units.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_projection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(use_live => ensures live_projection_rule(owner_matches, newer, inside_cutoff, use_live)))]
pub fn use_live_projection(owner_matches: bool, newer: bool, inside_cutoff: bool) -> bool {
    owner_matches && newer && inside_cutoff
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FleetRowFacts {
    pub stopped: bool,
    pub cpu: bool,
    pub memory: bool,
    pub disk: bool,
    pub cpu_incomplete: bool,
    pub memory_incomplete: bool,
    pub disk_incomplete: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FleetRowCount {
    pub running: u64,
    pub excluded: u64,
    pub covered_cpu: bool,
    pub covered_memory: bool,
    pub covered_disk: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures fleet_row_count_rule(facts, count)))]
pub fn fleet_row_count(facts: &FleetRowFacts) -> FleetRowCount {
    FleetRowCount {
        running: if facts.stopped { 0 } else { 1 },
        excluded: if facts.cpu_incomplete || facts.memory_incomplete || facts.disk_incomplete {
            1
        } else {
            0
        },
        covered_cpu: facts.cpu,
        covered_memory: facts.memory,
        covered_disk: facts.disk,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures keep_report_bucket_rule(covered_is_zero, expected_is_zero, keep)))]
pub fn keep_report_bucket(covered_is_zero: bool, expected_is_zero: bool) -> bool {
    !covered_is_zero || !expected_is_zero
}
