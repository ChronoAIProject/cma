//! Exact paging, custody and quantity decisions for allocation-usage reads.
use cma_types::MAX_PAGE_SIZE;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_snapshot_read_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SnapshotReadFailure {
    InvalidContinuation,
    DriverError,
}

#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures
    usage_snapshot_error_rule(continuation, command_code, failure)
))]
pub fn usage_snapshot_error(continuation: bool, command_code: Option<i32>) -> SnapshotReadFailure {
    // MongoDB SnapshotTooOld invalidates only a continuation cursor.
    if continuation && command_code == Some(239) {
        SnapshotReadFailure::InvalidContinuation
    } else {
        SnapshotReadFailure::DriverError
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(recheck => ensures usage_recheck_rule(rows, recheck)))]
pub fn usage_recheck(rows: usize) -> bool {
    rows != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageRowIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures usage_identity_rule(id, owner, identity)))]
pub fn usage_row_identity<'a>(
    id: Option<&'a str>,
    owner: Option<&'a str>,
) -> Option<UsageRowIdentity<'a>> {
    match (id, owner) {
        (Some(id), Some(owner)) => Some(UsageRowIdentity { id, owner }),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(filter => ensures usage_owner_scope_rule(owner, filter)))]
pub fn usage_owner_scope(owner: Option<&str>) -> Option<(&'static str, &str)> {
    match owner {
        Some(owner) => Some(("owner", owner)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures usage_state_lookup_rule(sandbox_id, key)))]
pub fn usage_state_lookup(sandbox_id: &str) -> (&'static str, &str) {
    ("_id", sandbox_id)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageCustody {
    Present,
    InvalidContinuation,
    ChangedDuringRead,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures usage_custody_rule(continuation, expected, actual, result)))]
pub fn usage_custody(continuation: bool, expected: u64, actual: u64) -> UsageCustody {
    if actual == expected {
        UsageCustody::Present
    } else if continuation {
        UsageCustody::InvalidContinuation
    } else {
        UsageCustody::ChangedDuringRead
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures usage_page_rule(limit, cursor, admitted)))]
pub fn usage_page_admitted(limit: u16, cursor: Option<&[u8]>) -> bool {
    if limit == 0 || u32::from(limit) > MAX_PAGE_SIZE {
        return false;
    }
    match cursor {
        Some(value) => !value.is_empty() && value.len() <= 256,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(revision => ensures usage_revision_rule(parsed, revision)))]
pub fn usage_cursor_revision(parsed: Option<i64>) -> Option<i64> {
    match parsed {
        Some(revision) if revision > 0 => Some(revision),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(lookahead => ensures usage_lookahead_rule(limit, lookahead)))]
pub fn usage_page_lookahead(limit: u16) -> i64 {
    i64::from(limit) + 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures usage_retained_rule(rows, limit, count)))]
pub fn usage_page_retained(rows: usize, limit: u16) -> (usize, bool) {
    if rows > usize::from(limit) {
        (rows - 1, true)
    } else {
        (rows, false)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredQuantity {
    Signed32(i32),
    Signed64(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QuantityRefusal {
    InvalidType,
    Negative,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures usage_quantity_rule(quantity, result)))]
pub fn usage_summary_quantity(quantity: StoredQuantity) -> Result<u64, QuantityRefusal> {
    let signed = match quantity {
        StoredQuantity::Signed32(value) => i64::from(value),
        StoredQuantity::Signed64(value) => value,
        StoredQuantity::Other => return Err(QuantityRefusal::InvalidType),
    };
    if signed < 0 {
        Err(QuantityRefusal::Negative)
    } else {
        Ok(signed as u64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures usage_summary_schema_rule(observed, admitted)))]
pub fn usage_summary_schema(observed: Option<bool>) -> bool {
    observed == Some(true)
}
