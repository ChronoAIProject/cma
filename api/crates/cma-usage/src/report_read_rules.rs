//! Retained latest-view selection and refresh.
use crate::sandbox_metrics::{MetricsError, ReportStatus};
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
