//! Qualification of retained credential maintenance and delivery.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_rules_spec.rs");

// Rule — Only the unleased managed pending generation can be replaced, and only while its provider key is not the active key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_replacement_rule(operation_leased, managed, generation, pending, previous_key, pending_key, result)))]
pub fn pending_replacement(
    operation_leased: bool,
    managed: bool,
    generation: u64,
    pending: u64,
    previous_key: Option<&str>,
    pending_key: &str,
) -> bool {
    !operation_leased && managed && generation == pending && previous_key != Some(pending_key)
}

// Rule — Delivery is current only for an active, bound Sandbox, the exact pending authority and latest generation, and an unused key at a nondecreasing timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_delivery_rule(active, bound, exact_pending, generation, pending, previous_key, pending_key, at_is_current, result)))]
#[allow(clippy::too_many_arguments)]
pub fn credential_delivery(
    active: bool,
    bound: bool,
    exact_pending: bool,
    generation: u64,
    pending: u64,
    previous_key: Option<&str>,
    pending_key: &str,
    at_is_current: bool,
) -> bool {
    active
        && bound
        && exact_pending
        && generation == pending
        && previous_key != Some(pending_key)
        && at_is_current
}

// Rule — A credential can be delivered only under the exact recorded effective grant scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_scope_rule(pending_scope, effective_scope, result)))]
pub fn credential_scope(pending_scope: &str, effective_scope: &str) -> bool {
    pending_scope == effective_scope
}

// Rule — Independent active rotation uses a positive credential custody generation as its wire fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rotation_generation_rule(generation, result)))]
pub fn rotation_generation(generation: u64) -> Option<u64> {
    if generation == 0 {
        None
    } else {
        Some(generation)
    }
}

// Rule — Sandbox publication must advance to the next revision or refuse at the maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_revision_rule(revision, result)))]
pub fn credential_revision(revision: u64) -> Option<u64> {
    revision.checked_add(1)
}

// Rule — A managed pending credential must expire strictly after the current clock plus the required margin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_delivery_valid_rule(now, expires, margin, result)))]
pub fn managed_delivery_valid(now: u64, expires: Option<u64>, margin: u64) -> bool {
    match expires {
        Some(expiry) => expiry > now.saturating_add(margin),
        None => false,
    }
}

// Rule — Rotate at the earlier of maximum age or expiry minus margin, refusing any unrepresentable timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_rotation_due_rule(issued, expiration, age, margin, result)))]
// The explicit checked branches allow Verus to verify each overflow refusal.
#[allow(clippy::question_mark)]
pub fn credential_rotation_due(issued: u64, expiration: u64, age: u64, margin: u64) -> Option<u64> {
    let age_due = match issued.checked_add(age) {
        Some(value) => value,
        None => return None,
    };
    let expiry_due = match expiration.checked_sub(margin) {
        Some(value) => value,
        None => return None,
    };
    Some(age_due.min(expiry_due))
}
