//! When a Home Backup may be claimed for deletion, and when its deletion may be recorded.

use cma_sandbox_domain::home_backup::HomeBackupScheduleState;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("expiry_rules_spec.rs");

/// One time comparison that the database makes while it selects the row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct HomeBackupTimeTest<'a> {
    /// The MongoDB comparison operator.
    pub operator: &'static str,
    /// The given timestamp, or the path of a stored one.
    pub time: &'a str,
    /// The clock of the caller, or the clock of the database when absent.
    pub clock: Option<&'a str>,
}

/// The new lease must still run, and a lease in the row must have ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct HomeBackupClaimWindow<'a> {
    pub new_lease: [HomeBackupTimeTest<'a>; 2],
    pub old_lease: [HomeBackupTimeTest<'a>; 2],
}

// Rule — Both times of a claim must be canonical timestamps.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_claim_times_rule(now, until, allowed)
))]
pub fn home_backup_claim_times_allowed(now: Option<u64>, until: Option<u64>) -> bool {
    now.is_some() && until.is_some()
}

// Rule — A claim needs a lease that ends after both clocks. An earlier lease must have ended on both.
#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    ensures home_backup_claim_window_rule(now, until, window)
))]
pub fn home_backup_claim_window<'a>(now: &'a str, until: &'a str) -> HomeBackupClaimWindow<'a> {
    let lease = "$lease.expires_at";
    HomeBackupClaimWindow {
        new_lease: [
            HomeBackupTimeTest {
                operator: "$gt",
                time: until,
                clock: None,
            },
            HomeBackupTimeTest {
                operator: "$gt",
                time: until,
                clock: Some(now),
            },
        ],
        old_lease: [
            HomeBackupTimeTest {
                operator: "$lte",
                time: lease,
                clock: None,
            },
            HomeBackupTimeTest {
                operator: "$lte",
                time: lease,
                clock: Some(now),
            },
        ],
    }
}

// Rule — A ready or failed backup expires only when its retention has ended on both clocks.
#[cfg_attr(verus_keep_ghost, verus_spec(tests =>
    ensures home_backup_retention_end_rule(now, tests)
))]
pub fn home_backup_retention_ended(now: &str) -> [HomeBackupTimeTest<'_>; 2] {
    let retention = "$retention.expires_at";
    [
        HomeBackupTimeTest {
            operator: "$lte",
            time: retention,
            clock: None,
        },
        HomeBackupTimeTest {
            operator: "$lte",
            time: retention,
            clock: Some(now),
        },
    ]
}

// Rule — A deletion is recorded only under a running lease, and never before it was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(tests =>
    ensures home_backup_deletion_window_rule(now, observed_at, tests)
))]
pub fn home_backup_deletion_window<'a>(
    now: &'a str,
    observed_at: &'a str,
) -> [HomeBackupTimeTest<'a>; 3] {
    let lease = "$lease.expires_at";
    [
        HomeBackupTimeTest {
            operator: "$gt",
            time: lease,
            clock: None,
        },
        HomeBackupTimeTest {
            operator: "$gt",
            time: lease,
            clock: Some(now),
        },
        HomeBackupTimeTest {
            operator: "$lte",
            time: observed_at,
            clock: None,
        },
    ]
}

// Rule — An erasure needs an erasing schedule without a capture in flight and without a lease.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_erasure_parent_rule(state, has_in_flight, has_lease, allowed)
))]
pub fn home_backup_erasure_parent_allowed(
    state: HomeBackupScheduleState,
    has_in_flight: bool,
    has_lease: bool,
) -> bool {
    matches!(state, HomeBackupScheduleState::Erasing) && !has_in_flight && !has_lease
}
