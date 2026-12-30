#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("config_rules_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceInterval {
    Original,
    Alternate,
}

// Rule — CLAUDE.md §5, The database is the only authority. Waiting for another custodian uses at most the ordinary retry delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_pending_interval_rule(retry, custody, result)))]
pub fn workspace_pending_interval(retry: u128, custody: u128) -> WorkspaceInterval {
    if custody < retry {
        WorkspaceInterval::Alternate
    } else {
        WorkspaceInterval::Original
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. An independently renewed lease retains its configured duration. Other workers need at least the full operation budget plus the settlement margin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_execution_interval_rule(renewable, current, minimum, result)))]
pub fn workspace_execution_interval(
    renewable: bool,
    current: u128,
    minimum: u128,
) -> WorkspaceInterval {
    if renewable || current >= minimum {
        WorkspaceInterval::Original
    } else {
        WorkspaceInterval::Alternate
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Enabling replica leases selects the scoped grant duration; disabling them by itself leaves the previous duration in use.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_replica_interval_rule(enabled, result)))]
pub fn workspace_replica_interval(enabled: bool) -> WorkspaceInterval {
    if enabled {
        WorkspaceInterval::Alternate
    } else {
        WorkspaceInterval::Original
    }
}
