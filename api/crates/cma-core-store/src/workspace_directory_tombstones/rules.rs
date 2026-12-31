//! Validate stored directory tombstone lineage and text fields.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TombstoneParentFacts<'a> {
    pub owner: &'a str,
    pub revision: u64,
    pub status: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures tombstone_parent_rule(&expected, &observed, matches)))]
pub fn tombstone_parent_matches(
    expected: TombstoneParentFacts<'_>,
    observed: TombstoneParentFacts<'_>,
) -> bool {
    expected.owner == observed.owner
        && expected.revision == observed.revision
        && expected.status == observed.status
        && observed.status != "retired"
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures tombstone_home_rule(expected, observed, matches)))]
pub fn tombstone_home_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

// Unicode General Category Cc includes exactly the C0, DELETE and C1 controls.
// https://www.unicode.org/Public/UCD/latest/ucd/UnicodeData.txt
#[cfg_attr(verus_keep_ghost, verus_spec(control => ensures tombstone_control_rule(scalar, control)))]
pub fn tombstone_is_control(scalar: u32) -> bool {
    scalar < 32 || (127 <= scalar && scalar < 160)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tombstone_component_rule(component, valid)))]
pub fn tombstone_component_allowed(component: &str) -> bool {
    !component.is_empty() && component != "." && component != ".."
}
