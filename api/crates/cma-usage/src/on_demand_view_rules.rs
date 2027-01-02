//! Scope, retry and presentation decisions for ordinary report views.
use crate::sandbox_metrics::{
    MetricsError, RefreshState, ReportStatus, Result, REPORT_TTL_SECONDS,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("on_demand_view_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ON_DEMAND_ATTEMPTS: u8 = 3;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OnDemandKey<'a> {
    pub field: &'static str,
    pub prefix: &'static str,
    pub selection: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures on_demand_key_rule(selection, &key)))]
pub fn on_demand_key(selection: &str) -> OnDemandKey<'_> {
    OnDemandKey {
        field: "query_hash",
        prefix: "on-demand:",
        selection,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OnDemandRetained<'a> {
    pub query_match: Result<bool>,
    pub principal: Option<&'a str>,
    pub admin: Option<bool>,
    pub has_kind: bool,
    pub status: &'a ReportStatus,
    pub expires_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OnDemandJob {
    Reuse,
    Start,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    on_demand_job_rule(principal, admin, &retained, at, refresh, result)
))]
pub fn on_demand_job(
    principal: &str,
    admin: bool,
    retained: OnDemandRetained<'_>,
    at: u64,
    refresh: bool,
) -> Result<OnDemandJob> {
    let query_match = retained.query_match?;
    if !query_match
        || retained.principal != Some(principal)
        || retained.admin != Some(admin)
        || retained.has_kind
    {
        return Err(MetricsError::Unavailable);
    }
    if retained.expires_at <= at {
        return Ok(OnDemandJob::Start);
    }
    match retained.status {
        ReportStatus::Pending => Ok(OnDemandJob::Reuse),
        ReportStatus::Ready if !refresh => Ok(OnDemandJob::Reuse),
        ReportStatus::Failed if !refresh => Err(MetricsError::Unavailable),
        _ => Ok(OnDemandJob::Start),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures on_demand_retry_rule(attempt, error, delay)))]
pub fn on_demand_retry(attempt: u8, error: &MetricsError) -> Option<u64> {
    match (attempt, error) {
        (0, MetricsError::Unavailable) => Some(25),
        (1, MetricsError::Unavailable) => Some(50),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OnDemandPresentation<'a> {
    pub completed_at: Option<u64>,
    pub stale: bool,
    pub state: RefreshState,
    pub report_id: Option<&'a str>,
    pub retry_after_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    on_demand_presentation_rule(status, expires_at, at, freshness, report_id, result)
))]
pub fn on_demand_presentation<'a>(
    status: &ReportStatus,
    expires_at: u64,
    at: u64,
    freshness: u64,
    report_id: &'a str,
) -> Result<OnDemandPresentation<'a>> {
    match status {
        ReportStatus::Ready => {
            let completed = expires_at
                .checked_sub(REPORT_TTL_SECONDS)
                .ok_or(MetricsError::Unavailable)?;
            Ok(OnDemandPresentation {
                completed_at: Some(completed),
                stale: at.saturating_sub(completed) >= freshness,
                state: RefreshState::Idle,
                report_id: None,
                retry_after_seconds: 0,
            })
        }
        ReportStatus::Pending => Ok(OnDemandPresentation {
            completed_at: None,
            stale: false,
            state: RefreshState::Pending,
            report_id: Some(report_id),
            retry_after_seconds: 2,
        }),
        ReportStatus::Failed => Err(MetricsError::Unavailable),
    }
}
