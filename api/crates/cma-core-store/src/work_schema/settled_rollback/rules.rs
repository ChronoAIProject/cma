//! Identity checks for retained runtime update rollback evidence.

use crate::rules::lower_hex_64;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RollbackReceiptRuntime<'a> {
    pub target_image: Option<&'a str>,
    pub original_image: Option<&'a str>,
    pub actual_image: Option<&'a str>,
    pub runtime_id: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures settled_rollback_runtime_binding(receipt, requested_image, retained_image, retained_id, matches)))]
pub fn receipt_runtime_matches(
    receipt: RollbackReceiptRuntime<'_>,
    requested_image: &str,
    retained_image: &str,
    retained_id: &str,
) -> bool {
    matches!(receipt.target_image, Some(target) if target == requested_image)
        && matches!(receipt.original_image, Some(original) if original == retained_image)
        && matches!(receipt.actual_image, Some(actual) if actual == retained_image)
        && matches!(receipt.runtime_id, Some(id) if id == retained_id)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RollbackTarget<'a> {
    pub operation_id: Option<&'a str>,
    pub origin_fence: Option<u64>,
    pub target_image: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures settled_rollback_target_binding(target, operation_id, origin_fence, requested_image, matches)))]
pub fn target_binding_matches(
    target: RollbackTarget<'_>,
    operation_id: &str,
    origin_fence: u64,
    requested_image: &str,
) -> bool {
    matches!(target.operation_id, Some(id) if id == operation_id)
        && target.origin_fence == Some(origin_fence)
        && matches!(target.target_image, Some(image) if image == requested_image)
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures settled_rollback_unfinished_request(started, completed, failed_at, failure, retained_transition, eligible)))]
pub fn unfinished_failed_request(
    started: bool,
    completed: bool,
    failed_at: bool,
    failure: bool,
    retained_transition: bool,
) -> bool {
    started && failure && !(completed || failed_at || retained_transition)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiptBounds {
    pub target_deadline_at_ms: i64,
    pub write_fence: u64,
    pub origin_fence: u64,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures settled_rollback_receipt_bounds(rollback_deadline, target_deadline, write_fence, origin_fence, generation, bounds)))]
pub fn receipt_bounds(
    rollback_deadline: Option<i64>,
    target_deadline: Option<i64>,
    write_fence: Option<u64>,
    origin_fence: Option<u64>,
    generation: Option<u64>,
) -> Option<ReceiptBounds> {
    rollback_deadline?;
    let target_deadline_at_ms = target_deadline?;
    let write_fence = write_fence?;
    let origin_fence = origin_fence?;
    let generation = generation?;
    if origin_fence == 0 || origin_fence > write_fence || generation == 0 {
        return None;
    }
    Some(ReceiptBounds {
        target_deadline_at_ms,
        write_fence,
        origin_fence,
        generation,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(operation => ensures settled_rollback_receipt_marker(rollback, request_id, operation_id, digest, operation)))]
pub fn receipt_operation<'a>(
    rollback: Option<bool>,
    request_id: Option<&str>,
    operation_id: Option<&'a str>,
    digest: Option<&[u8]>,
) -> Option<&'a str> {
    let request = request_id?;
    let operation = operation_id?;
    let digest = digest?;
    if rollback != Some(true) || request == "" || operation == "" || !lower_hex_64(digest) {
        return None;
    }
    Some(operation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalReceipt<'a> {
    Absent,
    Malformed,
    Fields {
        fence: Option<i64>,
        digest: Option<&'a [u8]>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalReceiptError {
    Document,
    Fence,
    Digest,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settled_rollback_terminal_receipt(receipt, result)))]
pub fn terminal_receipt_fence(
    receipt: TerminalReceipt<'_>,
) -> Result<Option<i64>, TerminalReceiptError> {
    let (fence, digest) = match receipt {
        TerminalReceipt::Absent => return Ok(None),
        TerminalReceipt::Malformed => return Err(TerminalReceiptError::Document),
        TerminalReceipt::Fields { fence, digest } => (fence, digest),
    };
    let fence = match fence {
        Some(fence) if fence >= 0 => fence,
        _ => return Err(TerminalReceiptError::Fence),
    };
    match digest {
        Some(digest) if lower_hex_64(digest) => Ok(Some(fence)),
        _ => Err(TerminalReceiptError::Digest),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(integer => ensures settled_rollback_integer_width(wide, narrow, integer)))]
pub fn receipt_integer(wide: Option<i64>, narrow: Option<i32>) -> Option<i64> {
    if wide.is_some() {
        wide
    } else if let Some(value) = narrow {
        Some(value as i64)
    } else {
        None
    }
}

/// Rule — A display keeps a readable answer and reports an unreadable receipt
/// as unsettled with the original diagnostic for the caller to log.
#[cfg_attr(verus_keep_ghost, verus_spec(display => ensures settled_rollback_display(read, display)))]
pub fn rollback_for_display<E>(read: Result<bool, E>) -> (bool, Option<E>) {
    match read {
        Ok(settled) => (settled, None),
        Err(error) => (false, Some(error)),
    }
}
