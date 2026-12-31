//! Keep counted shared metadata allocated only while its reservation is held.

use std::{fmt, ops::Deref, sync::Arc};

/// No weak or raw Arc handle escapes. Every strong owner participates in
/// Arc::into_inner, so exactly one racing final drop extracts the value.
pub struct SharedCustody<T> {
    inner: Option<Arc<T>>,
}

impl<T> SharedCustody<T> {
    /// The caller must admit the Arc layout before constructing this handle.
    // formal: blocked — Store the caller payload under one Arc. | Standard library Arc allocation | Allocate the original supplied payload once; same_custody_address checks identity of its retained owners. | ingress_custody::shared_custody_tracks_allocation_identity_and_keeps_the_original_payload
    pub fn new(value: T) -> Self {
        Self {
            inner: Some(Arc::new(value)),
        }
    }

    // formal: core — Compare the exact live allocations observed through the opaque Arc owners. | Arc allocation boundary | Each as_ptr returns the allocation's original payload address for the same sized type. | ingress_budget::custody::same_custody_address
    pub fn ptr_eq(left: &Self, right: &Self) -> bool {
        same_custody_address(
            Arc::as_ptr(left.inner.as_ref().unwrap()).addr(),
            Arc::as_ptr(right.inner.as_ref().unwrap()).addr(),
        )
    }
}

impl<T> Clone for SharedCustody<T> {
    // formal: blocked — Retain a strong owner for the same allocated payload. | Standard library Arc reference counting | Clone the original slot; same_custody_address checks allocation identity and release_slot transfers each original strong owner once on drop. | ingress_custody::shared_custody_tracks_allocation_identity_and_keeps_the_original_payload
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T> Deref for SharedCustody<T> {
    type Target = T;
    // formal: blocked — Borrow the original payload from the live strong owner. | Standard library Option and Arc dereference | Only Drop calls release_slot to clear the slot. | ingress_custody::shared_custody_tracks_allocation_identity_and_keeps_the_original_payload
    fn deref(&self) -> &T {
        self.inner.as_ref().unwrap()
    }
}

impl<T: fmt::Debug> fmt::Debug for SharedCustody<T> {
    // formal: blocked — Delegate formatting to the original payload. | Standard library Debug callback | Borrow the same live payload and pass through its formatting result. | ingress_custody::shared_custody_tracks_allocation_identity_and_keeps_the_original_payload
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.deref().fmt(formatter)
    }
}

impl<T> Drop for SharedCustody<T> {
    // formal: core — Transfer the held owner once, then drop only the payload elected by Arc. | Arc reference-count boundary | Clear the original slot through the proved transfer before the final-owner election and destruction. | ingress_budget::custody::release_slot
    fn drop(&mut self) {
        if let Some(inner) = release_slot(&mut self.inner) {
            // into_inner frees the Arc backing before returning its extracted
            // value. Only then may dropping that value return counted permits.
            drop(Arc::into_inner(inner));
        }
    }
}

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_spec.rs");

// Rule — Clear the custody slot and transfer its exact old contents once.
#[cfg_attr(verus_keep_ghost, verus_spec(released =>
    ensures release_slot_rule(*old(slot), *final(slot), released),
))]
pub fn release_slot<T>(slot: &mut Option<T>) -> Option<T> {
    slot.take()
}

// Rule — Shared custody identity requires the exact same live allocation address.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures custody_identity_rule(left, right, same),
))]
pub fn same_custody_address(left: usize, right: usize) -> bool {
    left == right
}
