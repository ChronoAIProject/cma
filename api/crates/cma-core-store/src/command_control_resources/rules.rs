#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Row<T> {
    Missing,
    Empty,
    Present(T),
}

// Rule — Preserve driver exhaustion separately from the empty retained-row sentinel.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_row_rule(observed, result)))]
pub fn control_row<T>(observed: Option<(bool, T)>) -> Row<T> {
    match observed {
        None => Row::Missing,
        Some((true, _)) => Row::Empty,
        Some((false, value)) => Row::Present(value),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Lookup<T> {
    ResourceOnly,
    WithControl(T),
}

// Rule — Include the two bounded command lookups only for a targeted control.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_lookup_rule(target, result)))]
pub fn lookup<T>(target: Option<T>) -> Lookup<T> {
    match target {
        Some(target) => Lookup::WithControl(target),
        None => Lookup::ResourceOnly,
    }
}
