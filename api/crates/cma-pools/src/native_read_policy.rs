//! Plain inputs shared by scheduled and administrative native pool reads.

use crate::warm_pool::WarmPoolStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_read_policy_spec.rs");

/// Stored lifecycle tags for all live and transitioning pool targets, in query order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures non_retired_pool_status_rule(result)))]
pub fn non_retired_pool_statuses() -> [&'static str; 4] {
    [
        WarmPoolStatus::Preparing.as_str(),
        WarmPoolStatus::Active.as_str(),
        WarmPoolStatus::Draining.as_str(),
        WarmPoolStatus::Removing.as_str(),
    ]
}

/// Yield the target scan after each completed group of four decoded rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures target_scan_yield_rule(decoded, result)))]
pub fn target_scan_should_yield(decoded: usize) -> bool {
    decoded.is_multiple_of(4)
}
