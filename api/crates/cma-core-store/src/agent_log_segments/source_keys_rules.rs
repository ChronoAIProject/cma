//! Catalog and source-probe decisions for the whole-Agent sequence check.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_keys_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures source_index_ready_rule(pending, ready)))]
pub fn source_index_ready(pending: usize) -> bool {
    pending == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SourceIndexPlan<T> {
    Inspect,
    Qualify(T),
    Qualified(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures source_index_plan_rule(observed, plan)))]
pub fn source_index_plan<T>(observed: Option<(T, bool)>) -> SourceIndexPlan<T> {
    match observed {
        None => SourceIndexPlan::Inspect,
        Some((cache, false)) => SourceIndexPlan::Qualify(cache),
        Some((cache, true)) => SourceIndexPlan::Qualified(cache),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(cache => ensures source_index_refresh_rule(plan, command_error, cache)))]
pub fn source_index_refresh<T>(plan: SourceIndexPlan<T>, command_error: bool) -> Option<T> {
    match plan {
        SourceIndexPlan::Qualified(cache) if command_error => Some(cache),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SourceProbeCharge<T> {
    Document(T),
    Empty(usize),
}

// BSON 1.1 defines an empty document as its four-byte length and zero terminator.
// https://bsonspec.org/spec.html
#[cfg_attr(verus_keep_ghost, verus_spec(charge => ensures source_probe_charge_rule(row, charge)))]
pub fn source_probe_charge<T>(row: Option<T>) -> SourceProbeCharge<T> {
    match row {
        Some(row) => SourceProbeCharge::Document(row),
        None => SourceProbeCharge::Empty(5),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OutsideSourceRange;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_outside_rule(found, result)))]
pub fn source_outside(found: bool) -> Result<(), OutsideSourceRange> {
    if found {
        Err(OutsideSourceRange)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SourceRangePlan {
    Malformed,
    Prefetched(bool),
    ReadOutside,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures source_range_plan_rule(malformed, prefetched, plan)))]
pub fn source_range_plan(malformed: bool, prefetched: Option<bool>) -> SourceRangePlan {
    if malformed {
        SourceRangePlan::Malformed
    } else {
        match prefetched {
            Some(found) => SourceRangePlan::Prefetched(found),
            None => SourceRangePlan::ReadOutside,
        }
    }
}
