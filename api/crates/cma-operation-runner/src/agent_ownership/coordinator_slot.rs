use std::sync::Arc;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("coordinator_slot_spec.rs");

/// The exact local authority and any in-flight acquisition for one Agent.
pub struct Slot<Authority, LeaseWrite> {
    pub authority: Option<Arc<Authority>>,
    pub acquisition: Option<Arc<LeaseWrite>>,
}

impl<Authority, LeaseWrite> Default for Slot<Authority, LeaseWrite> {
    // formal: no decision — Construct an empty slot without constructing either member.
    fn default() -> Self {
        Self {
            authority: None,
            acquisition: None,
        }
    }
}

impl<Authority, LeaseWrite> Slot<Authority, LeaseWrite> {
    // formal: blocked — Project addresses of the two live Arc handles for slot_retains_authority. | coordinator_slot_owns_only_the_retained_allocation
    pub fn owns(&self, authority: &Arc<Authority>) -> bool {
        let retained = self
            .authority
            .as_ref()
            .map(|current| Arc::as_ptr(current).addr());
        slot_retains_authority(retained, Arc::as_ptr(authority).addr())
    }
}

// Rule — A slot owns only the exact allocation it currently retains.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_authority_result(retained, requested, result)))]
pub fn slot_retains_authority(retained: Option<usize>, requested: usize) -> bool {
    match retained {
        Some(address) => address == requested,
        None => false,
    }
}
