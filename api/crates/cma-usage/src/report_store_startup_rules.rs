//! Reporting pool settings and the bulk-update driver response.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_store_startup_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const REPORT_POOL_DEADLINE_SECONDS: u64 = 2;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportingPoolSettings {
    pub max_pool_size: u32,
    pub min_pool_size: u32,
    pub max_connecting: u32,
    pub connect_timeout_seconds: u64,
    pub server_selection_timeout_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(settings => ensures
    reporting_pool_settings_rule(pool_size, &settings)
))]
pub fn reporting_pool_settings(pool_size: u32) -> ReportingPoolSettings {
    ReportingPoolSettings {
        max_pool_size: pool_size,
        min_pool_size: 0,
        max_connecting: 1,
        connect_timeout_seconds: REPORT_POOL_DEADLINE_SECONDS,
        server_selection_timeout_seconds: REPORT_POOL_DEADLINE_SECONDS,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    report_bulk_update_allowed_rule(updates, allowed)
))]
pub fn report_bulk_update_allowed(updates: usize) -> bool {
    updates <= 200
}

#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures
    report_bulk_update_applied_rule(write_errors, write_concern_present, applied)
))]
pub fn report_bulk_update_applied(write_errors: Option<usize>, write_concern_present: bool) -> bool {
    !write_concern_present && !matches!(write_errors, Some(count) if count != 0)
}
