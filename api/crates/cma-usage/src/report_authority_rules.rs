use crate::{
    sandbox_metrics::ReportStatus, usage_export::completeness_rules::retained_text_matches,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_authority_rules_spec.rs");

/// A missing live Sandbox leaves the retained owner authoritative.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    receipt_owner_rule(retained, live, result)
))]
pub fn receipt_owner_matches(retained: &str, live: Option<Option<&str>>) -> bool {
    match live {
        None => true,
        Some(owner) => retained_text_matches(owner, retained),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum JobStatus {
    Pending,
    Ready,
    Failed,
}

impl From<&ReportStatus> for JobStatus {
    // formal: no decision — Project each report status into the corresponding decision input.
    fn from(status: &ReportStatus) -> Self {
        match status {
            ReportStatus::Pending => Self::Pending,
            ReportStatus::Ready => Self::Ready,
            ReportStatus::Failed => Self::Failed,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    on_demand_identity_rule(query_matches, principal, admin, job_principal, job_admin, has_kind, result)
))]
pub fn on_demand_identity(
    query_matches: bool,
    principal: &str,
    admin: bool,
    job_principal: Option<&str>,
    job_admin: Option<bool>,
    has_kind: bool,
) -> bool {
    query_matches
        && retained_text_matches(job_principal, principal)
        && job_admin == Some(admin)
        && !has_kind
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OnDemandJob {
    Reuse,
    Start,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    on_demand_job_rule(identity_matches, expires, at, status, refresh, result)
))]
pub fn on_demand_job(
    identity_matches: bool,
    expires: u64,
    at: u64,
    status: JobStatus,
    refresh: bool,
) -> OnDemandJob {
    if !identity_matches {
        return OnDemandJob::Unavailable;
    }
    if expires <= at {
        return OnDemandJob::Start;
    }
    match status {
        JobStatus::Pending => OnDemandJob::Reuse,
        JobStatus::Ready if !refresh => OnDemandJob::Reuse,
        JobStatus::Failed if !refresh => OnDemandJob::Unavailable,
        _ => OnDemandJob::Start,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OnDemandView {
    pub generated_at: Option<u64>,
    pub stale: bool,
    pub retry_after_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    on_demand_view_rule(status, expires, ttl, at, freshness, result)
))]
pub fn on_demand_view(
    status: JobStatus,
    expires: u64,
    ttl: u64,
    at: u64,
    freshness: u64,
) -> Option<OnDemandView> {
    let generated_at = match status {
        JobStatus::Ready => Some(expires.checked_sub(ttl)?),
        JobStatus::Pending => None,
        JobStatus::Failed => return None,
    };
    Some(OnDemandView {
        generated_at,
        stale: match generated_at {
            Some(completed) => at.saturating_sub(completed) >= freshness,
            None => false,
        },
        retry_after_seconds: if generated_at.is_some() { 0 } else { 2 },
    })
}
