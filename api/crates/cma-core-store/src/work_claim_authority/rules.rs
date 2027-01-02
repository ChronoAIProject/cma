//! Qualify the stored ordinary claim and optional acquisition deadline.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEDGER_MAINTENANCE_FIELD: &str = "ledger_maintenance";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerMaintenanceGuard {
    pub field: &'static str,
    pub operator: &'static str,
    pub exists: bool,
}

/// Rule — Ordinary work requires the maintenance field to be absent, including when its value would be null.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures ordinary_ledger_guard_rule(guard)))]
pub fn ordinary_ledger_guard() -> LedgerMaintenanceGuard {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("ledger_maintenance");
        reveal_strlit("$exists");
    }
    LedgerMaintenanceGuard {
        field: LEDGER_MAINTENANCE_FIELD,
        operator: "$exists",
        exists: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures held_work_fence_rule(holder, fence, result)))]
pub fn held_work_fence(holder: &str, fence: u64) -> Option<i64> {
    if holder.is_empty() || fence == 0 || fence > i64::MAX as u64 {
        None
    } else {
        Some(fence as i64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquisitionDeadline {
    Due,
    Future(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_deadline_rule(until, result)))]
pub fn acquisition_deadline(until: Option<i64>) -> AcquisitionDeadline {
    match until {
        Some(until) => AcquisitionDeadline::Future(until),
        None => AcquisitionDeadline::Due,
    }
}

/// What a stored time must be beside the clock of the server.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredTime {
    Due,
    Held,
}

/// The comparison of a stored time with the server clock. MongoDB sorts null before every time,
/// so a time that cannot be read needs its own refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ServerTimeTest {
    pub refuse_unreadable: bool,
    pub operator: &'static str,
}

/// Due includes the current moment, held excludes it. No row is both.
#[cfg_attr(verus_keep_ghost, verus_spec(test => ensures server_time_rule(wanted, test)))]
pub fn server_time_test(wanted: StoredTime) -> ServerTimeTest {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("$lte"); reveal_strlit("$gt"); }
    ServerTimeTest {
        refuse_unreadable: true,
        operator: match wanted {
            StoredTime::Due => "$lte",
            StoredTime::Held => "$gt",
        },
    }
}

/// Work is available when it is due and its lease is absent, null or due.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AvailabilityPlan {
    pub ready: StoredTime,
    pub free_lease_types: [&'static str; 2],
    pub ended_lease: StoredTime,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures availability_rule(plan)))]
pub fn availability_plan() -> AvailabilityPlan {
    AvailabilityPlan {
        ready: StoredTime::Due,
        free_lease_types: ["missing", "null"],
        ended_lease: StoredTime::Due,
    }
}

/// The two copies of a held expiry and their comparison with the server clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HeldExpiryPlan {
    pub read: &'static str,
    pub copy: &'static str,
    pub expiry: StoredTime,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures held_expiry_rule(plan)))]
pub fn held_expiry_plan() -> HeldExpiryPlan {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("$work_lease_expires_at"); reveal_strlit("$record.work.lease.expires_at"); }
    HeldExpiryPlan {
        read: "$work_lease_expires_at",
        copy: "$record.work.lease.expires_at",
        expiry: StoredTime::Held,
    }
}
