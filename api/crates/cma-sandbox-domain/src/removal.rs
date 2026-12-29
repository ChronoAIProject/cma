//! Numbered Workspace removal identity and restart eligibility.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("removal_spec.rs");

/// Workspace and numbered custody facts read before settling a removal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RemovalLease<'a> {
    pub removing: bool,
    pub remove_kind: bool,
    pub workspace_id: &'a str,
    pub revision: u64,
    pub operation_id: &'a str,
    pub holder: &'a str,
    pub authority_fence: u64,
    pub originating_fence: u64,
}

// Rule — A removal identifies its exact Workspace and a numbered admission or restart under a nonempty holder and a valid originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_lease_result(input, result)))]
pub fn valid_removal_lease(input: RemovalLease<'_>) -> bool {
    if !input.removing
        || !input.remove_kind
        || input.holder.is_empty()
        || input.originating_fence == 0
        || input.originating_fence > input.authority_fence
    {
        return false;
    }
    let operation = input.operation_id.as_bytes();
    let workspace = input.workspace_id.as_bytes();
    let Some(rest) = consume_prefix(operation, b"workspace:") else {
        return false;
    };
    let Some(rest) = consume_prefix(rest, workspace) else {
        return false;
    };
    matches_removal_number(rest, input.revision, input.originating_fence)
}

// Rule — A first removal identifies a published revision and a restart identifies the immediate predecessor of the originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_number_result(tail@, revision, origin, result)))]
fn matches_removal_number(tail: &[u8], revision: u64, origin: u64) -> bool {
    if let Some(number) = consume_prefix(tail, b":remove:") {
        if let Some(number) = canonical_removal_number(number) {
            if number <= revision {
                return true;
            }
        }
    }
    if let Some(number) = consume_prefix(tail, b":remove-after:") {
        if let Some(number) = canonical_removal_number(number) {
            return number.checked_add(1) == Some(origin);
        }
    }
    false
}

// Rule — Return the exact remaining bytes when the entire prefix matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_prefix_result(bytes@, prefix@, result)))]
fn consume_prefix<'a>(bytes: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if bytes.len() < prefix.len() {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= prefix.len(), prefix.len() <= bytes.len(), prefix_matched(bytes@, prefix@, index as int), decreases prefix.len() - index))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            return None;
        }
        index += 1;
    }
    Some(&bytes[index..bytes.len()])
}

// Rule — Read a nonzero canonical ASCII decimal that fits in the stored counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_removal_number_result(bytes@, result)))]
fn canonical_removal_number(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes[0] == b'0' {
        return None;
    }
    let mut value = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= bytes.len(), bytes.len() > 0, bytes[0] != b'0', decimal_prefix(bytes@, index as int), representable_prefixes(bytes@, index as int), value as int == decimal_value(bytes@, index as int), decreases bytes.len() - index))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            return None;
        }
        let next = u128::from(value) * 10 + u128::from(byte - b'0');
        if next > u128::from(u64::MAX) {
            return removal_number_overflow(bytes, index, next);
        }
        value = next as u64;
        index += 1;
    }
    Some(value)
}

// Rule — The full removal identity must still be valid when its numbered deadline is reached.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_restart_result(lease, deadline_at_ms, now_ms, result)))]
pub fn removal_restart_due(lease: RemovalLease<'_>, deadline_at_ms: i64, now_ms: i64) -> bool {
    valid_removal_lease(lease) && now_ms >= deadline_at_ms
}

// Rule — An overflowing decimal prefix makes its complete canonical number unrepresentable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires index < bytes.len(), value as int == decimal_value(bytes@, (index as int) + 1), value > (u64::MAX as u128), ensures canonical_removal_number_result(bytes@, result)))]
fn removal_number_overflow(bytes: &[u8], index: usize, value: u128) -> Option<u64> {
    let _ = (bytes, index, value);
    None
}
