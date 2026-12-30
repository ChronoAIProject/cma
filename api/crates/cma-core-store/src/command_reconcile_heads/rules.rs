#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HeadScan {
    Empty,
    Read,
    TooMany,
}

// Rule — An empty list needs no query and an over-limit list is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_scan_rule(count, maximum, result)))]
pub fn plan_head_scan(count: usize, maximum: usize) -> HeadScan {
    if count == 0 {
        HeadScan::Empty
    } else if count <= maximum {
        HeadScan::Read
    } else {
        HeadScan::TooMany
    }
}

// Rule — Return the stored ID only for a nonempty ID in the requested schema version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_identity_rule(id, observed, expected, result)))]
pub fn head_identity(id: &str, observed: Option<i64>, expected: i64) -> Option<&str> {
    if id.is_empty() || observed != Some(expected) {
        return None;
    }
    Some(id)
}

// Rule — Required sequence coordinates accept exactly the stored nonnegative integer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_coordinate_rule(value, result)))]
pub fn coordinate(value: Option<i64>) -> Option<u64> {
    let value = value?;
    if value < 0 {
        return None;
    }
    Some(value as u64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredCoordinate {
    Absent,
    Integer(i64),
    Invalid,
}

// Rule — An absent optional coordinate is valid while malformed or negative values are refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_optional_coordinate_rule(value, result)))]
pub fn optional_coordinate(value: StoredCoordinate) -> Option<Option<u64>> {
    match value {
        StoredCoordinate::Absent => Some(None),
        StoredCoordinate::Integer(value) => Some(Some(coordinate(Some(value))?)),
        StoredCoordinate::Invalid => None,
    }
}

// Rule — Placement retains the outer parent only when the stored parent and shard agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_parent_rule(parent, stored_parent, observed_shard, expected_shard, result)))]
pub fn placement_parent<'a>(
    parent: &'a str,
    stored_parent: Option<&str>,
    observed_shard: Option<u64>,
    expected_shard: u64,
) -> Option<&'a str> {
    let stored = stored_parent?;
    if parent.is_empty() || stored != parent || observed_shard != Some(expected_shard) {
        return None;
    }
    Some(parent)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ApprovalField {
    Absent,
    Present,
    Invalid,
}

// Rule — Only a working Agent with an absent approval can use the ordinary working hint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == reconcile_approval_rule(working, approval)))]
pub fn working_without_approval(working: bool, approval: ApprovalField) -> bool {
    working && matches!(approval, ApprovalField::Absent)
}
