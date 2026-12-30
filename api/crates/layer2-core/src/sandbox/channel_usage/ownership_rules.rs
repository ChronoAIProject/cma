//! Exact binding and bridge authority used by retained channel mutations.

use super::ChannelBindingReference;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ownership_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ChannelBindingIdentity<'a> {
    pub binding: &'a str,
    pub bridge: &'a str,
    pub partition: &'a str,
    pub generation: u64,
    pub previous: Option<&'a str>,
}

// Projection — Borrow every field of the retained binding reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_binding_identity_rule(reference, result)))]
pub fn channel_binding_identity(reference: &ChannelBindingReference) -> ChannelBindingIdentity<'_> {
    ChannelBindingIdentity {
        binding: reference.binding_id.as_str(),
        bridge: reference.bridge_id.as_str(),
        partition: reference.partition_id.as_str(),
        generation: reference.generation,
        previous: match &reference.previous_binding_id {
            Some(id) => Some(id.as_str()),
            None => None,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_predecessor_rule(next, predecessor, result)))]
pub fn channel_predecessor_matches(
    next: ChannelBindingIdentity<'_>,
    predecessor: Option<ChannelBindingIdentity<'_>>,
) -> bool {
    match (next.previous, predecessor) {
        (None, None) => true,
        (Some(id), Some(previous)) => {
            id == previous.binding
                && next.bridge == previous.bridge
                && next.partition == previous.partition
                && match previous.generation.checked_add(1) {
                    Some(generation) => next.generation == generation,
                    None => false,
                }
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_channel_binding_rule(left, right, result)))]
pub fn exact_channel_binding(
    left: ChannelBindingIdentity<'_>,
    right: ChannelBindingIdentity<'_>,
) -> bool {
    left.binding == right.binding
        && left.bridge == right.bridge
        && left.partition == right.partition
        && left.generation == right.generation
        && match (left.previous, right.previous) {
            (None, None) => true,
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_channel_member_rule(active@, expected, result)))]
pub fn retained_channel_member(
    active: &[ChannelBindingIdentity<'_>],
    expected: ChannelBindingIdentity<'_>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= active.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] same_channel_binding(active@[i], expected),
        decreases active.len() - index,
    ))]
    while index < active.len() {
        if exact_channel_binding(active[index], expected) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_actor_owns_introduced_rule(actor_bridge, binding, result)))]
pub fn channel_actor_owns_introduced(
    actor_bridge: &str,
    binding: ChannelBindingIdentity<'_>,
) -> bool {
    actor_bridge == binding.bridge
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChannelExistingAction {
    Use,
    Detach,
}

// Rule — Return the first index with the requested binding ID, or no index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_channel_position_rule(active@, binding, result)))]
pub fn active_channel_position(active: &[ChannelBindingIdentity<'_>], binding: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= active.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] active@[i]).binding@ != binding@,
        decreases active.len() - index,
    ))]
    while index < active.len() {
        if active[index].binding == binding {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_actor_owns_target_rule(actor_bridge, binding, action, active@, historical, result)))]
pub fn channel_actor_owns_target(
    actor_bridge: &str,
    binding: &str,
    action: ChannelExistingAction,
    active: &[ChannelBindingIdentity<'_>],
    historical: Option<ChannelBindingIdentity<'_>>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= active.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] active@[i]).binding@ != binding@,
        decreases active.len() - index,
    ))]
    while index < active.len() {
        let found = active[index];
        if found.binding == binding {
            return found.bridge == actor_bridge;
        }
        index += 1;
    }
    match (action, historical) {
        (ChannelExistingAction::Use, Some(found)) => {
            found.binding == binding && found.bridge == actor_bridge
        }
        _ => false,
    }
}
