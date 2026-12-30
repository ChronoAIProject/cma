//! Reuse and reservation rules for ordinary reports.
use crate::report_view_admission_rules::report_reservation_room;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportRead {
    ById,
    ByQuery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportReuse {
    Reuse,
    Expired,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionBudget {
    pub global_bytes: i64,
    pub tenant_bytes: i64,
    pub report_bytes: i64,
    pub queue: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_reuse_rule(read, failed, retired, expires, at, retire_after, result)
))]
pub fn report_reuse(
    read: ReportRead,
    failed: bool,
    retired: bool,
    expires: u64,
    at: u64,
    retire_after: Option<i64>,
) -> ReportReuse {
    if matches!(read, ReportRead::ByQuery) && failed {
        return ReportReuse::Unavailable;
    }
    if retired
        || expires <= at
        || (matches!(read, ReportRead::ById)
            && matches!(retire_after, Some(until) if until <= at as i64))
    {
        return ReportReuse::Expired;
    }
    if failed {
        ReportReuse::Unavailable
    } else {
        ReportReuse::Reuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_admission_room_rule(budget, global, tenant, queued, result)
))]
pub fn report_admission_room(
    budget: &AdmissionBudget,
    global: i64,
    tenant: i64,
    queued: u64,
) -> bool {
    report_reservation_room(global, budget.global_bytes, budget.report_bytes)
        && report_reservation_room(tenant, budget.tenant_bytes, budget.report_bytes)
        && queued < budget.queue
}
