//! Which homes one discovery page covers and what becomes of their schedules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_sandbox_domain::status::SandboxStatus;

use super::expiry_rules::HomeBackupTimeTest;
#[cfg(verus_keep_ghost)]
use super::retirement_rules::home_backup_retirement_home_rule;
use super::retirement_rules::{home_backup_retirement_home_matches, HomeBackupRetirementHome};

#[cfg(verus_keep_ghost)]
include!("discovery_rules_spec.rs");

// Rule — A page asks for at least one row and at most the given maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_discovery_page_rule(limit, maximum, allowed)
))]
pub fn home_backup_discovery_page_allowed(limit: u16, maximum: u16) -> bool {
    limit != 0 && limit <= maximum
}

// Rule — Read one row beyond the page, which shows whether another page follows.
#[cfg_attr(verus_keep_ghost, verus_spec(rows =>
    ensures home_backup_discovery_read_rule(limit, rows)
))]
pub fn home_backup_discovery_read_limit(limit: u16) -> i64 {
    limit as i64 + 1
}

/// The rows of one page and whether another page follows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeBackupDiscoveryRows {
    pub kept: usize,
    pub continues: bool,
}

// Rule — Keep at most one page. Only a row beyond it continues the discovery.
#[cfg_attr(verus_keep_ghost, verus_spec(rows =>
    ensures home_backup_discovery_rows_rule(read, limit, rows)
))]
pub fn home_backup_discovery_rows(read: usize, limit: u16) -> HomeBackupDiscoveryRows {
    if read > limit as usize {
        HomeBackupDiscoveryRows {
            kept: limit as usize,
            continues: true,
        }
    } else {
        HomeBackupDiscoveryRows {
            kept: read,
            continues: false,
        }
    }
}

// Rule — A Sandbox counts while it keeps a home that was not released.
#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    ensures home_backup_home_covered_rule(released, covered)
))]
pub fn home_backup_home_covered(released: Option<bool>) -> bool {
    match released {
        Some(released) => !released,
        None => false,
    }
}

/// What discovery does with the schedule of one attached home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeBackupScheduleStep {
    /// Only read it.
    Observe,
    /// Stop new captures.
    Retire,
    /// Create it when it is missing.
    Ensure,
}

// Rule — A legacy home is only observed. A native home is scheduled until its Sandbox retires.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures home_backup_schedule_step_rule(native, status, step)
))]
pub fn home_backup_schedule_step(native: bool, status: SandboxStatus) -> HomeBackupScheduleStep {
    if !native {
        return HomeBackupScheduleStep::Observe;
    }
    match status {
        SandboxStatus::Retiring | SandboxStatus::Retired => HomeBackupScheduleStep::Retire,
        _ => HomeBackupScheduleStep::Ensure,
    }
}

/// The stored schedule of a home, compared with the home that is attached now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeBackupStoredSchedule {
    Missing,
    Present,
    /// It belongs to another home.
    Foreign,
}

// Rule — A stored schedule counts only for exactly the attached home.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures home_backup_stored_schedule_rule(stored, attached, found)
))]
pub fn home_backup_stored_schedule(
    stored: Option<HomeBackupRetirementHome<'_>>,
    attached: HomeBackupRetirementHome<'_>,
) -> HomeBackupStoredSchedule {
    match stored {
        None => HomeBackupStoredSchedule::Missing,
        Some(stored) => {
            if home_backup_retirement_home_matches(stored, attached) {
                HomeBackupStoredSchedule::Present
            } else {
                HomeBackupStoredSchedule::Foreign
            }
        }
    }
}

// Rule — A ready backup covers its home only while its retention still runs at the caller's time.
#[cfg_attr(verus_keep_ghost, verus_spec(test =>
    ensures home_backup_retained_rule(now, test)
))]
pub fn home_backup_retained(now: &str) -> HomeBackupTimeTest<'_> {
    HomeBackupTimeTest {
        operator: "$gt",
        time: "$retention.expires_at",
        clock: Some(now),
    }
}
