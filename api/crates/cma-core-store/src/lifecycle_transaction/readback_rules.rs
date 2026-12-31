//! Decide which recorded lifecycle effects are confirmed and which changes publish a segment.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("readback_rules_spec.rs");

/// Rule — An effect is confirmed only when its row was found and equals the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures recorded_effect_confirmed_rule(found, confirmed)))]
pub fn recorded_effect_confirmed(found: Option<bool>) -> bool {
    match found {
        Some(equal) => equal,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentedChangeRoute {
    Missing,
    Complete,
    Publish,
}

/// Rule — Only a stored Agent with a segmented log publishes here. A changed Agent without a stored row is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures segmented_change_rule(format, route)))]
pub fn segmented_change(format: Option<bool>) -> SegmentedChangeRoute {
    match format {
        None => SegmentedChangeRoute::Missing,
        Some(false) => SegmentedChangeRoute::Complete,
        Some(true) => SegmentedChangeRoute::Publish,
    }
}
