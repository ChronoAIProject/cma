//! Retained latest-view selection and refresh.
use crate::sandbox_metrics::{GroupBy, MetricsError, ReportStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_read_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedViewRoute {
    Disabled,
    OnDemand,
    Retained,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures
    report_retained_route_rule(enabled, allowed, route)
))]
pub fn report_retained_route(enabled: bool, allowed: bool) -> RetainedViewRoute {
    if !enabled {
        RetainedViewRoute::Disabled
    } else if allowed {
        RetainedViewRoute::Retained
    } else {
        RetainedViewRoute::OnDemand
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedCandidate {
    CheckSelection,
    Refuse,
    Retry(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    report_retained_candidate_rule(active, status, action)
))]
pub fn report_retained_candidate(active: bool, status: &ReportStatus) -> RetainedCandidate {
    match (active, status) {
        (true, ReportStatus::Pending) | (false, ReportStatus::Ready) => {
            RetainedCandidate::CheckSelection
        }
        (true, _) => RetainedCandidate::Retry(2),
        (false, _) => RetainedCandidate::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_view_selection_result_rule(matched, result)
))]
pub fn report_view_selection_result(matched: Result<bool, MetricsError>) -> Result<(), MetricsError> {
    match matched {
        Ok(true) => Ok(()),
        Ok(false) => Err(MetricsError::Unavailable),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_view_completion_time_rule(generated, result)
))]
pub fn report_view_completion_time(generated: Option<i64>) -> Result<u64, MetricsError> {
    match generated {
        Some(seconds) if seconds >= 0 => Ok(seconds as u64),
        _ => Err(MetricsError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedViewPointer<'a> {
    InvalidId,
    InvalidRetention,
    Empty,
    Expired,
    Latest(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    report_latest_pointer_rule(latest, active, retain_until, at, plan)
))]
pub fn report_latest_pointer<'a>(
    latest: Option<Option<&'a str>>,
    active: Option<Option<&str>>,
    retain_until: Option<i64>,
    at: u64,
) -> RetainedViewPointer<'a> {
    if latest == Some(None) || active == Some(None) {
        return RetainedViewPointer::InvalidId;
    }
    let Some(Some(report)) = latest else {
        return RetainedViewPointer::Empty;
    };
    let Some(retain_until) = retain_until else {
        return RetainedViewPointer::InvalidRetention;
    };
    if retain_until <= at as i64 {
        RetainedViewPointer::Expired
    } else {
        RetainedViewPointer::Latest(report)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedNamespaceTime {
    GenerationMismatch,
    InvalidPointerTime,
    TimeMismatch,
    Generated(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    report_namespace_time_rule(pointer_generation, actual_generation, pointer_time, actual_time, action)
))]
pub fn report_namespace_time(
    pointer_generation: i64,
    actual_generation: Option<i64>,
    pointer_time: Option<i64>,
    actual_time: Option<i64>,
) -> RetainedNamespaceTime {
    if actual_generation != Some(pointer_generation) {
        return RetainedNamespaceTime::GenerationMismatch;
    }
    match pointer_time {
        Some(generated) if generated >= 0 => {
            if actual_time == Some(generated) {
                RetainedNamespaceTime::Generated(generated as u64)
            } else {
                RetainedNamespaceTime::TimeMismatch
            }
        }
        _ => RetainedNamespaceTime::InvalidPointerTime,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ViewRefreshAction<'a> {
    Enqueue,
    ReadActive(&'a str),
    Idle,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ViewRefreshPlan<'a> {
    pub stale: bool,
    pub action: ViewRefreshAction<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    report_view_refresh_plan_rule(generated, at, freshness, explicit, active, &plan)
))]
pub fn report_view_refresh_plan(
    generated: Option<u64>,
    at: u64,
    freshness: u64,
    explicit: bool,
    active: Option<&str>,
) -> ViewRefreshPlan<'_> {
    let stale = match generated {
        Some(generated) => at.saturating_sub(generated) >= freshness,
        None => false,
    };
    let action = if generated.is_none() || stale || explicit {
        ViewRefreshAction::Enqueue
    } else if let Some(active) = active {
        ViewRefreshAction::ReadActive(active)
    } else {
        ViewRefreshAction::Idle
    };
    ViewRefreshPlan { stale, action }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    report_view_completion_read_rule(status, generated, read)
))]
pub fn report_view_completion_read(status: &ReportStatus, generated: Option<u64>) -> bool {
    matches!(status, ReportStatus::Ready) && generated.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedEnqueueAction {
    Pending(String),
    Defer(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    report_enqueue_refresh_rule(has_ready, observed, action)
))]
pub fn report_enqueue_refresh(
    has_ready: bool,
    observed: Result<String, MetricsError>,
) -> Result<RetainedEnqueueAction, MetricsError> {
    match observed {
        Ok(report_id) => Ok(RetainedEnqueueAction::Pending(report_id)),
        Err(error) if has_ready && matches!(error, MetricsError::Busy | MetricsError::Unavailable) => {
            Ok(RetainedEnqueueAction::Defer(30))
        }
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures report_active_refresh_error_rule(error, delay)))]
pub fn report_active_refresh_error(error: MetricsError) -> Result<u64, MetricsError> {
    match error {
        MetricsError::Expired | MetricsError::Unavailable => Ok(2),
        other => Err(other),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    report_live_owner_rule(admin, principal, live, allowed)
))]
pub fn report_live_owner(admin: bool, principal: &str, live: Option<Option<&str>>) -> bool {
    admin || match live {
        None => true,
        Some(Some(owner)) => owner == principal,
        Some(None) => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(owner => ensures report_scope_owner_rule(principal, admin, owner)))]
pub fn report_scope_owner(principal: &str, admin: bool) -> Option<&str> {
    if admin { None } else { Some(principal) }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures report_agent_pin_rule(pinned, actual, matches)))]
pub fn report_agent_pin(pinned: Option<&str>, actual: &str) -> bool {
    matches!(pinned, Some(expected) if expected == actual)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportChartFamily {
    Total,
    ExplicitOwner,
    RankedOwner,
    RankedSandbox,
}

#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures report_chart_family_label_rule(family, label)))]
pub fn report_chart_family_label(family: &ReportChartFamily) -> &'static str {
    match family {
        ReportChartFamily::Total => "chart_total",
        ReportChartFamily::ExplicitOwner => "chart_explicit_owner",
        ReportChartFamily::RankedOwner => "chart_owner",
        ReportChartFamily::RankedSandbox => "chart_sandbox",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportChartRoute {
    Family(ReportChartFamily),
    SpecificSandbox { verify_initial: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures
    report_chart_route_rule(group, series_id, projections, &route)
))]
pub fn report_chart_route(
    group: GroupBy,
    series_id: Option<&str>,
    projections: bool,
) -> ReportChartRoute {
    match (group, series_id.is_some()) {
        (GroupBy::Total, _) => ReportChartRoute::Family(ReportChartFamily::Total),
        (GroupBy::Owner, true) => ReportChartRoute::Family(ReportChartFamily::ExplicitOwner),
        (GroupBy::Owner, false) => ReportChartRoute::Family(ReportChartFamily::RankedOwner),
        (GroupBy::Sandbox, false) => ReportChartRoute::Family(ReportChartFamily::RankedSandbox),
        (GroupBy::Sandbox, true) => ReportChartRoute::SpecificSandbox { verify_initial: projections },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportChartRead {
    Source,
    Projection,
    Busy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    report_chart_manifest_read_rule(family, has_family, read)
))]
pub fn report_chart_manifest_read(
    family: ReportChartFamily,
    has_family: Option<bool>,
) -> ReportChartRead {
    match has_family {
        Some(true) => ReportChartRead::Projection,
        Some(false) if matches!(family, ReportChartFamily::RankedOwner | ReportChartFamily::RankedSandbox) => {
            ReportChartRead::Busy
        }
        _ => ReportChartRead::Source,
    }
}
