//! Decisions for the resumable native Home inventory.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_inventory_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeInventoryPrefix {
    Refuse,
    Legacy,
    Claims,
    Native,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentRefusal<E> {
    Rejected(E),
    Retry(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_inventory_prefix_rule(zero_list, legacy, claims, result)))]
pub fn home_inventory_prefix(zero_list: bool, legacy: bool, claims: bool) -> HomeInventoryPrefix {
    if zero_list {
        HomeInventoryPrefix::Refuse
    } else if legacy {
        HomeInventoryPrefix::Legacy
    } else if claims {
        HomeInventoryPrefix::Claims
    } else {
        HomeInventoryPrefix::Native
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_inventory_reads_child_rule(cached, result)))]
pub fn home_inventory_reads_child<T>(cached: &Option<Option<T>>) -> bool {
    cached.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_inventory_attachment_refusal_rule(refusal, result)))]
pub fn home_inventory_attachment_refusal<E>(refusal: AttachmentRefusal<E>) -> (E, bool) {
    match refusal {
        AttachmentRefusal::Rejected(error) => (error, true),
        AttachmentRefusal::Retry(error) => (error, false),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_inventory_claim_request_rule(native, request, result)))]
pub fn home_inventory_claim_request<T>(native: bool, request: &T) -> Option<&T> {
    if native {
        Some(request)
    } else {
        None
    }
}
