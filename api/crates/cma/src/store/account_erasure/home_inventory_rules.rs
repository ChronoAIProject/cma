//! Physical inventory gates for the Account erasure executor.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_inventory_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(native => ensures native_inventory_enabled_rule(enabled, native)))]
pub fn native_inventory_enabled(enabled: Option<bool>) -> bool {
    matches!(enabled, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures native_census_required_rule(scope, required)))]
pub fn native_census_required(scope: usize) -> bool {
    scope != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures inventory_clear_rule(present, clear)))]
pub fn inventory_clear(present: usize) -> bool {
    present == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(applies => ensures listed_home_applies_rule(scoped_sandbox, known_volume, applies)))]
pub fn listed_home_applies(scoped_sandbox: bool, known_volume: bool) -> bool {
    scoped_sandbox || known_volume
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ListedHome<'a> {
    pub volume: &'a str,
    pub scoped_sandbox: bool,
    pub known_volume: bool,
}

/// Preserve every applicable volume identity in provider order.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures listed_home_matches_rule(rows@, matches@),
))]
pub fn listed_home_matches<'a>(rows: &[ListedHome<'a>]) -> Vec<&'a str> {
    let mut matches = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            matches@ == listed_home_prefix(rows@, index as nat),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = &rows[index];
        if listed_home_applies(row.scoped_sandbox, row.known_volume) {
            matches.push(row.volume);
        }
        #[cfg(verus_keep_ghost)]
        proof! { reveal_with_fuel(listed_home_prefix, 2); }
        index += 1;
    }
    matches
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocationProbe {
    ConfirmExact,
    Unproven,
    Skip,
}

#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures allocation_probe_rule(native_inventory, native_home, probe)))]
pub fn allocation_probe(native_inventory: bool, native_home: bool) -> AllocationProbe {
    match (native_inventory, native_home) {
        (_, true) => AllocationProbe::ConfirmExact,
        (true, false) => AllocationProbe::Unproven,
        (false, false) => AllocationProbe::Skip,
    }
}
