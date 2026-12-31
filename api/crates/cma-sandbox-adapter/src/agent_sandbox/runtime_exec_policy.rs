//! Native relay framing and retry decisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_exec_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayReadinessFailure {
    Unreadable,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_accepts_prefix_rule(observed@, marker@, result)))]
pub fn relay_accepts_prefix(observed: &[u8], marker: &[u8]) -> bool {
    if observed.is_empty() || observed.len() > marker.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= observed.len(),
            observed.len() > 0,
            observed.len() <= marker.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] observed@[i] == marker@[i],
        decreases observed.len() - index,
    ))]
    for index in 0..observed.len() {
        if observed[index] != marker[index] {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_success_status_rule(status, result)))]
pub fn relay_success_status(status: Option<&str>) -> bool {
    matches!(status, Some(value) if value == "Success")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_uses_legacy_rule(failure, result)))]
pub fn relay_uses_legacy(failure: RelayReadinessFailure) -> bool {
    matches!(failure, RelayReadinessFailure::Unreadable)
}
