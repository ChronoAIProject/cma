use crate::{completeness_contract::compare_utf8, range::Range};
use std::cmp::Ordering::Equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_preparation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_input_identity_rule(actual, expected, result)
))]
pub fn measured_input_identity(actual: [&str; 3], expected: [&str; 3]) -> bool {
    matches!(compare_utf8(actual[0], expected[0]), Equal)
        && matches!(compare_utf8(actual[1], expected[1]), Equal)
        && matches!(compare_utf8(actual[2], expected[2]), Equal)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    lifecycle_slice_rule(capture, minute, covered_until, source_gap, result)
))]
pub fn lifecycle_slice(
    capture: Range,
    minute: Range,
    covered_until: u64,
    source_gap: bool,
) -> (Range, Option<&'static str>) {
    let slice = Range {
        from: capture.from.max(minute.from),
        to: capture.to.min(minute.to),
    };
    let hold = if source_gap || slice.from != covered_until {
        Some("lifecycle_gap")
    } else {
        None
    };
    (slice, hold)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    lifecycle_hold_rule(covered_until, minute_end, prior, result)
))]
pub fn lifecycle_hold(covered_until: u64, minute_end: u64, prior: Option<&str>) -> Option<&str> {
    if covered_until != minute_end {
        Some("lifecycle_incomplete")
    } else {
        prior
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Generation<'a> {
    Runtime(Option<u64>),
    Home(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Incarnation<'a> {
    pub id: Option<&'a str>,
    pub generation: Generation<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    incarnation_text_rule(left, right, result)
))]
pub fn incarnation_text_matches(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => matches!(compare_utf8(left, right), Equal),
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    incarnation_rule(left, right, result)
))]
pub fn incarnation_matches(left: Incarnation<'_>, right: Incarnation<'_>) -> bool {
    incarnation_text_matches(left.id, right.id)
        && match (left.generation, right.generation) {
            (Generation::Runtime(left), Generation::Runtime(right)) => left == right,
            (Generation::Home(left), Generation::Home(right)) => {
                incarnation_text_matches(left, right)
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IncarnationUpdate {
    pub replace: bool,
    pub hold: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    incarnation_update_rule(current, incoming, result)
))]
pub fn incarnation_update(
    current: Incarnation<'_>,
    incoming: Incarnation<'_>,
) -> IncarnationUpdate {
    if current.id.is_some() && !incarnation_matches(current, incoming) {
        let hold = match incoming.generation {
            Generation::Runtime(_) => "mixed_runtime_incarnations",
            Generation::Home(_) => "mixed_home_incarnations",
        };
        return IncarnationUpdate {
            replace: false,
            hold: Some(hold),
        };
    }

    let hold = match incoming.generation {
        Generation::Runtime(generation) if incoming.id.is_none() || generation.is_none() => {
            Some("logical_runtime_missing")
        }
        Generation::Home(generation) if incoming.id.is_none() || generation.is_none() => {
            Some("logical_home_missing")
        }
        _ => None,
    };
    IncarnationUpdate {
        replace: true,
        hold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BridgeUpdate {
    pub merge_residual: bool,
    pub hold: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_bridge_update_rule(current, residual, binding_identity, physical_identity, result)
))]
pub fn measured_bridge_update(
    current: bool,
    residual: bool,
    binding_identity: bool,
    physical_identity: bool,
) -> BridgeUpdate {
    BridgeUpdate {
        merge_residual: !current && residual,
        hold: if (current || residual) && binding_identity && physical_identity {
            None
        } else {
            Some("resource_attribution_conflict")
        },
    }
}
