//! Decide which isolated driver epoch can be retired.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("isolated_pool_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementAccess {
    LeaveFallback,
    MarkOwned,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EpochRotation {
    pub replacement: u64,
    pub next: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures epoch_ownership_rule(owned, action)))]
pub fn retirement_access(owned: bool) -> RetirementAccess {
    if owned {
        RetirementAccess::MarkOwned
    } else {
        RetirementAccess::LeaveFallback
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolated_epoch_rotation_rule(active, failed, next, result)))]
pub fn rotation_plan(active: Option<u64>, failed: u64, next: u64) -> Option<EpochRotation> {
    if crate::rules::failed_epoch_is_current(active, failed) {
        Some(EpochRotation {
            replacement: next,
            next: next.saturating_add(1),
        })
    } else {
        None
    }
}
