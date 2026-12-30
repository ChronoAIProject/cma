#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_row_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowLifecycleStatus<'a> {
    Absent,
    Unavailable,
    Authoritative {
        parked: bool,
        status: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_row_status_rule(override_status, lifecycle, stored, result)
))]
pub fn report_row_status<'a>(
    override_status: Option<&'a str>,
    lifecycle: RowLifecycleStatus<'a>,
    stored: &'a str,
) -> &'a str {
    if let Some(status) = override_status {
        return status;
    }
    match lifecycle {
        RowLifecycleStatus::Absent => stored,
        RowLifecycleStatus::Unavailable => "unavailable",
        RowLifecycleStatus::Authoritative { parked: true, .. } => "failed",
        RowLifecycleStatus::Authoritative { status, .. } => status.unwrap_or(stored),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_row_purge_at_rule(expires_at, result)
))]
pub fn report_row_purge_at(expires_at: u64) -> Option<i64> {
    let milliseconds = expires_at.checked_add(60)?.checked_mul(1000)?;
    Some(milliseconds as i64)
}
