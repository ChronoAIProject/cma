//! Bind a Workspace removal to its admitted Agent inventory and process-zero receipts.

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
include!("workspace_removal_pending_rules_spec.rs");

/// The request must list every admitted slot exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_removal_inventory_rule(request_count, listed@, admitted@, result)))]
pub fn pending_removal_inventory(request_count: usize, listed: &[&[u8]], admitted: &[&[u8]]) -> bool {
    if request_count != listed.len() || listed.len() != admitted.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= listed@.len() == admitted@.len(),
            request_count == listed@.len(),
            forall |i: int| 0 <= i < index ==> same_bytes(#[trigger] listed@[i]@, admitted@[i]@),
        decreases listed@.len() - index,
    ))]
    while index < listed.len() {
        if !exact_bytes(listed[index], admitted[index]) {
            return false;
        }
        index += 1;
    }
    true
}

/// A stop receipt confirms its own slot only for the admitted removal and zero live processes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_removal_receipt_rule(receipt@, expected@, live, slot, result)))]
pub fn pending_removal_receipt<S>(receipt: &[u8], expected: &[u8], live: u32, slot: S) -> Result<S, ()> {
    if exact_bytes(receipt, expected) && live == 0 {
        Ok(slot)
    } else {
        Err(())
    }
}

/// Removing a pending slot consumes exactly one confirmation. A missing slot cannot confirm again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_removal_confirm_rule(removed, result)))]
pub fn pending_removal_confirm<S>(removed: Option<S>) -> Result<S, ()> {
    match removed {
        Some(slot) => Ok(slot),
        None => Err(()),
    }
}

/// Publication carries the original removal request only after all slots have confirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_removal_publish_rule(remaining, request, result)))]
pub fn pending_removal_publish<R>(remaining: usize, request: R) -> Result<R, ()> {
    if remaining == 0 {
        Ok(request)
    } else {
        Err(())
    }
}
