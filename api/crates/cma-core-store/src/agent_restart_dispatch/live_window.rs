//! The stored time bounds of a live Restart.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("live_window_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestartLiveWindow {
    pub conjunction: &'static str,
    pub comparison: &'static str,
    pub fields: [&'static str; 2],
}

// Rule — A live Restart requires both its numbered lease and its own deadline to end strictly after the server time.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures restart_live_window_rule(&plan)))]
pub fn restart_live_window() -> RestartLiveWindow {
    RestartLiveWindow {
        conjunction: "$and",
        comparison: "$gt",
        fields: ["$op_lease.lease_until_ms", "$op_lease.deadline_at_ms"],
    }
}
