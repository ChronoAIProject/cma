verus! {

pub open spec fn report_retained_route_rule(enabled: bool, allowed: bool, route: RetainedViewRoute) -> bool {
    &&& (route is Disabled) <==> !enabled
    &&& (route is OnDemand) <==> enabled && !allowed
    &&& (route is Retained) <==> enabled && allowed
}

pub open spec fn report_retained_candidate_rule(
    active: bool, status: &ReportStatus, action: RetainedCandidate,
) -> bool {
    let eligible = if active { *status is Pending } else { *status is Ready };
    &&& (action is CheckSelection) <==> eligible
    &&& (action is Refuse) <==> !active && !eligible
    &&& (action matches RetainedCandidate::Retry(seconds) && seconds == 2) <==> active && !eligible
}

pub open spec fn report_view_selection_result_rule(
    matched: Result<bool, MetricsError>, result: Result<(), MetricsError>,
) -> bool {
    match matched {
        Ok(true) => result == Ok(()),
        Ok(false) => result == Err(MetricsError::Unavailable),
        Err(error) => result == Err(error),
    }
}

pub open spec fn report_view_completion_time_rule(
    generated: Option<i64>, result: Result<u64, MetricsError>,
) -> bool {
    match generated {
        Some(time) if time >= 0 => {
            result matches Ok(seconds) && seconds as int == time as int
        },
        _ => result == Err(MetricsError::Unavailable),
    }
}

pub open spec fn report_enqueue_refresh_rule(
    has_ready: bool, observed: Result<String, MetricsError>,
    action: Result<RetainedEnqueueAction, MetricsError>,
) -> bool {
    match observed {
        Ok(id) => action == Ok(RetainedEnqueueAction::Pending(id)),
        Err(error) => {
            if has_ready && (error is Busy || error is Unavailable) {
                action == Ok(RetainedEnqueueAction::Defer(30))
            } else {
                action == Err(error)
            }
        }
    }
}

pub open spec fn report_active_refresh_error_rule(
    error: MetricsError, delay: Result<u64, MetricsError>,
) -> bool {
    if error is Expired || error is Unavailable {
        delay == Ok(2)
    } else {
        delay == Err(error)
    }
}

pub open spec fn report_latest_pointer_rule(
    latest: Option<Option<&str>>, active: Option<Option<&str>>, retain_until: Option<i64>,
    at: u64, plan: RetainedViewPointer<'_>,
) -> bool {
    let valid_tags = latest != Some(None) && active != Some(None);
    let has_latest = latest matches Some(Some(report));
    &&& (plan is InvalidId) <==> !valid_tags
    &&& (plan is InvalidRetention) <==> valid_tags && has_latest && retain_until.is_none()
    &&& (plan is Empty) <==> (valid_tags && !has_latest)
    &&& (plan is Expired) <==> (valid_tags && has_latest
        && (retain_until matches Some(retained) && retained <= at as i64))
    &&& plan matches RetainedViewPointer::Latest(id) ==> latest == Some(Some(id))
}

pub open spec fn report_namespace_time_rule(
    pointer_generation: i64, actual_generation: Option<i64>, pointer_time: Option<i64>,
    actual_time: Option<i64>, action: RetainedNamespaceTime,
) -> bool {
    let same_generation = actual_generation == Some(pointer_generation);
    let valid_time = pointer_time matches Some(time) && time >= 0;
    &&& (action is GenerationMismatch) <==> !same_generation
    &&& (action is InvalidPointerTime) <==> same_generation && !valid_time
    &&& (action is TimeMismatch) <==> same_generation && valid_time && actual_time != pointer_time
    &&& action matches RetainedNamespaceTime::Generated(seconds) ==>
        pointer_time matches Some(time) && seconds as int == time as int
}

pub open spec fn report_view_refresh_plan_rule(
    generated: Option<u64>, at: u64, freshness: u64, explicit: bool, active: Option<&str>,
    plan: &ViewRefreshPlan<'_>,
) -> bool {
    let stale = generated matches Some(from)
        && (freshness == 0 || at as int >= from as int + freshness as int);
    let enqueue = generated.is_none() || stale || explicit;
    &&& plan.stale <==> stale
    &&& (plan.action is Enqueue) <==> enqueue
    &&& (plan.action is Idle) <==> !enqueue && active.is_none()
    &&& plan.action matches ViewRefreshAction::ReadActive(id) ==> active == Some(id)
}

pub open spec fn report_view_completion_read_rule(status: &ReportStatus, generated: Option<u64>, read: bool) -> bool {
    read <==> (*status is Ready) && generated.is_none()
}

pub open spec fn report_live_owner_rule(admin: bool, principal: &str, live: Option<Option<&str>>, allowed: bool) -> bool {
    allowed <==> (admin || live.is_none() || (live matches Some(Some(owner)) && owner@ == principal@))
}

pub open spec fn report_scope_owner_rule(principal: &str, admin: bool, owner: Option<&str>) -> bool {
    &&& owner.is_none() <==> admin
    &&& owner matches Some(id) ==> id@ == principal@
}

pub open spec fn report_agent_pin_rule(pinned: Option<&str>, actual: &str, matches: bool) -> bool {
    matches <==> (pinned matches Some(expected) && expected@ == actual@)
}

pub open spec fn report_chart_family_label_rule(family: &ReportChartFamily, label: &str) -> bool {
    &&& (*family is Total) <==> label@ == "chart_total"@
    &&& (*family is ExplicitOwner) <==> label@ == "chart_explicit_owner"@
    &&& (*family is RankedOwner) <==> label@ == "chart_owner"@
    &&& (*family is RankedSandbox) <==> label@ == "chart_sandbox"@
}

pub open spec fn report_chart_route_rule(group: GroupBy, series_id: Option<&str>, projections: bool, route: &ReportChartRoute) -> bool {
    &&& (*route matches ReportChartRoute::Family(ReportChartFamily::Total)) <==> group is Total
    &&& (*route matches ReportChartRoute::Family(ReportChartFamily::ExplicitOwner)) <==> group is Owner && series_id.is_some()
    &&& (*route matches ReportChartRoute::Family(ReportChartFamily::RankedOwner)) <==> group is Owner && series_id.is_none()
    &&& (*route matches ReportChartRoute::Family(ReportChartFamily::RankedSandbox)) <==> group is Sandbox && series_id.is_none()
    &&& *route matches ReportChartRoute::SpecificSandbox { verify_initial } ==> verify_initial == projections
}

pub open spec fn report_chart_manifest_read_rule(family: ReportChartFamily, has_family: Option<bool>, read: ReportChartRead) -> bool {
    let ranked = family is RankedOwner || family is RankedSandbox;
    &&& (read is Projection) <==> has_family == Some(true)
    &&& (read is Busy) <==> has_family == Some(false) && ranked
    &&& (read is Source) <==> has_family.is_none() || (has_family == Some(false) && !ranked)
}

}
