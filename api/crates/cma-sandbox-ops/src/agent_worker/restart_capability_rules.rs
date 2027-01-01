use crate::review_rules::Capability;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_capability_rules_spec.rs");

/// The provider's static advertisement in the order used by its capability rule.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub type RestartCapabilityFlags = (bool, bool, bool, bool, bool, bool);

/// Rule — The selected Restart receiver must advertise every frozen Agent grant.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures restart_capabilities_cover_rule(offered, required@, covered)))]
pub fn restart_capabilities_cover(
    offered: RestartCapabilityFlags,
    required: &[Capability],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= required@.len(),
        forall|i: int| 0 <= i < index ==> capability_advertised(offered, #[trigger] required@[i]),
        decreases required@.len() - index,
    ))]
    while index < required.len() {
        let advertised = match required[index] {
            Capability::Conversation => offered.0,
            Capability::Snapshot => offered.1,
            Capability::Steer => offered.2,
            Capability::Interrupt => offered.3,
            Capability::Usage => offered.4,
            Capability::Resources => offered.5,
        };
        if !advertised {
            return false;
        }
        index += 1;
    }
    true
}
