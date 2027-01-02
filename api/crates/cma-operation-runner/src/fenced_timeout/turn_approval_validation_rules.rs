//! Validate the original approval policy header and retained operation rows.

use super::{timeout_hex, timeout_identifier};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_approval_validation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedApprovalHeader {
    pub admitted: i64,
    pub observed: i64,
    pub episode_limit: i64,
    pub cumulative_limit: i64,
    pub clock_valid_until: i64,
    pub offset_min: i64,
    pub offset_max: i64,
    pub operations: usize,
}

// Rule — Keep the admitted clocks, bounded budget, offset width and operation capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_approval_header_rule(header, valid)
))]
pub fn retained_approval_header_valid(header: &RetainedApprovalHeader) -> bool {
    let width = header.offset_max as i128 - header.offset_min as i128;
    0 <= header.admitted
        && header.admitted <= header.observed
        && 0 < header.episode_limit
        && header.episode_limit <= 300_000
        && 0 < header.cumulative_limit
        && header.cumulative_limit <= 300_000
        && header.admitted <= header.clock_valid_until
        && 0 <= width
        && width <= 4_000
        && header.operations <= 64
}

// Rule — The approval binds the exact original operation, model attempt, provider and authority digest shapes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_approval_binding_rule(operation, attempt, provider, authority, valid)
))]
pub fn retained_approval_binding_valid(
    operation: &str,
    attempt: &str,
    provider: &str,
    authority: &str,
) -> bool {
    timeout_identifier(operation, 256)
        && timeout_identifier(attempt, 256)
        && timeout_identifier(provider, 64)
        && timeout_hex(authority, 64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetainedApprovalResolution {
    Approved,
    Denied,
    Expired,
    Disconnected,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedApprovalRow<'a> {
    pub operation: &'a str,
    pub registered: i64,
    pub revision: u64,
    pub receipt: Option<&'a str>,
    pub review: Option<&'a str>,
    pub started: Option<i64>,
    pub expires: Option<i64>,
    pub ended: Option<i64>,
    pub resolution: Option<RetainedApprovalResolution>,
}

// Rule — A retained operation keeps its registration and exact receipt/episode shape after every earlier operation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_approval_row_rule(row, admitted, observed, earlier@, valid)
))]
pub fn retained_approval_row_valid(
    row: &RetainedApprovalRow<'_>,
    admitted: i64,
    observed: i64,
    earlier: &[&str],
) -> bool {
    if row.registered < admitted
        || row.registered > observed
        || row.revision > 9_007_199_254_740_991
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= earlier.len(), approval_header_of_row(row, admitted, observed),
            prior_approval_ids_differ(row.operation, earlier@, index as int),
        decreases earlier.len() - index,
    ))]
    while index < earlier.len() {
        if earlier[index] == row.operation {
            return false;
        }
        index += 1;
    }
    let begun = row.started.is_some();
    let resolved = row.resolution.is_some();
    if begun != row.expires.is_some()
        || begun != row.review.is_some()
        || begun != row.receipt.is_some()
        || resolved != row.ended.is_some()
        || (!begun && resolved)
        || matches!(row.ended, Some(end) if end < 0)
        || begun != (row.revision > 0)
    {
        return false;
    }
    if let Some(start) = row.started {
        if start < row.registered
            || start > observed
            || matches!(row.expires, Some(end) if end < start)
            || matches!(row.ended, Some(end) if end < start || end > observed)
        {
            return false;
        }
    }
    if let Some(review) = row.review {
        if !timeout_identifier(review, 256) {
            return false;
        }
    }
    if let Some(digest) = row.receipt {
        if !timeout_hex(digest, 64) {
            return false;
        }
    }
    !matches!(
        (row.resolution, row.ended, row.expires),
        (Some(RetainedApprovalResolution::Approved), Some(end), Some(expiry)) if end > expiry
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedApprovalOperation<'a> {
    pub attempt: &'a str,
    pub provider: &'a str,
    pub authority: &'a str,
    pub row: RetainedApprovalRow<'a>,
}

// Rule — Validate the budget header before inspecting the ordered original rows, and each binding before its stored episode.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_approval_budget_rule(header, operations@, valid)
))]
pub fn retained_approval_budget_valid(
    header: &RetainedApprovalHeader,
    operations: &[RetainedApprovalOperation<'_>],
) -> bool {
    if header.operations != operations.len() || !retained_approval_header_valid(header) {
        return false;
    }
    let mut earlier = Vec::with_capacity(operations.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= operations.len(), header.operations == operations.len(),
            retained_approval_header_rule(header, true),
            earlier@ =~= prefix_approval_ids(operations@, index as int),
            approval_prefix_valid(header, operations@, index as int),
        decreases operations.len() - index,
    ))]
    while index < operations.len() {
        let operation = &operations[index];
        if !retained_approval_binding_valid(
            operation.row.operation,
            operation.attempt,
            operation.provider,
            operation.authority,
        ) || !retained_approval_row_valid(
            &operation.row,
            header.admitted,
            header.observed,
            &earlier,
        ) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!approval_operation_valid(header, operations@, index as int));
                assert(!approval_prefix_valid(header, operations@, operations.len() as int));
            }
            return false;
        }
        earlier.push(operation.row.operation);
        index += 1;
    }
    true
}
