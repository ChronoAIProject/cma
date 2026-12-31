//! Closed decisions for owner-slot quota release and its acknowledgement.

use crate::outbox_settlement_rules::slot_release_lineage;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_quota_release_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotReleaseFlag {
    Released,
    Unreleased,
    Malformed,
}

// Rule — Only a stored scalar true acknowledges release. Missing and false are unreleased.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_release_flag_rule(observed, result)))]
pub fn quota_release_flag(observed: Result<Option<bool>, ()>) -> SlotReleaseFlag {
    match observed {
        Ok(Some(true)) => SlotReleaseFlag::Released,
        Ok(None | Some(false)) => SlotReleaseFlag::Unreleased,
        Err(()) => SlotReleaseFlag::Malformed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum QuotaOperation<'a> {
    Missing,
    Historical,
    Native(&'a str),
    Malformed,
}

// Rule — Historical release is explicitly null, while a native release retains its complete original operation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_release_operation_rule(observed, result)))]
pub fn quota_release_operation(observed: QuotaOperation<'_>) -> Option<Option<&str>> {
    match observed {
        QuotaOperation::Historical => Some(None),
        QuotaOperation::Native(operation) => Some(Some(operation)),
        QuotaOperation::Missing | QuotaOperation::Malformed => None,
    }
}

// Rule — A recorded release origin and its acknowledgement each have exactly their two original fields.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures quota_release_shape_rule(fields, exact)))]
pub fn quota_release_shape(fields: usize) -> bool {
    fields == 2
}

// Rule — A recorded origin fence must be positive before checking lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures quota_positive_fence_rule(fence, ready)))]
pub fn quota_positive_fence(fence: u64) -> bool {
    fence > 0
}

// Rule — A native receipt retains the admitted fence for its exact operation and predates a foreign admission.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures quota_native_lineage_rule(origin, current_op, release, admitted, current_fence, accepted)))]
pub fn quota_native_lineage(
    origin: &str,
    current_op: &str,
    release: u64,
    admitted: Option<i64>,
    current_fence: u64,
) -> Option<bool> {
    let admitted = match admitted {
        Some(fence) if fence >= 0 => fence as u64,
        Some(_) => return None,
        None => current_fence,
    };
    Some(slot_release_lineage(
        origin == current_op,
        release,
        admitted,
        current_fence,
    ))
}

// Rule — A historical row keeps its positive work-fence predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures quota_historical_fence_rule(next, fence)))]
pub fn quota_historical_fence(next: i64) -> Option<u64> {
    if next > 1 {
        Some((next - 1) as u64)
    } else {
        None
    }
}

// Rule — A recorded historical fence must equal its durable work-fence predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures quota_historical_lineage_rule(stored, predecessor, matches)))]
pub fn quota_historical_lineage(stored: u64, predecessor: u64) -> bool {
    stored == predecessor
}

// Rule — Only a lease-less historical Failed row can infer a missing release origin.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures quota_historical_source_rule(status, allowed)))]
pub fn quota_historical_source(status: &str) -> bool {
    status == "failed"
}

// Rule — A release acknowledgement keeps the exact optional operation and original admitted fence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures quota_acknowledgement_rule(recorded, expected, actual_fence, original_fence, accepted)))]
pub fn quota_acknowledgement(
    recorded: QuotaOperation<'_>,
    expected: Option<&str>,
    actual_fence: i64,
    original_fence: i64,
) -> bool {
    actual_fence == original_fence
        && match (recorded, expected) {
            (QuotaOperation::Historical, None) => true,
            (QuotaOperation::Native(recorded), Some(expected)) => recorded == expected,
            _ => false,
        }
}

// Rule — Owner admission retains a nonnegative durable fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures quota_owner_fence_rule(fence, valid)))]
pub fn quota_owner_fence(fence: i64) -> bool {
    fence >= 0
}

// Rule — A release is counted only when its original CAS matches exactly one row.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures quota_updated_once_rule(count, matched)))]
pub fn quota_updated_once(count: u64) -> bool {
    count == 1
}
