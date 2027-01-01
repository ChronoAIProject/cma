verus! {

pub open spec fn on_demand_key_rule(selection: &str, key: &OnDemandKey<'_>) -> bool {
    &&& key.field@ == "query_hash"@
    &&& key.prefix@ == "on-demand:"@
    &&& key.selection@ == selection@
}

pub open spec fn on_demand_job_rule(
    principal: &str,
    admin: bool,
    prior: &OnDemandRetained<'_>,
    at: u64,
    refresh: bool,
    result: Result<OnDemandJob>,
) -> bool {
    let identity = prior.query_match == Ok(true)
        && (prior.principal matches Some(owner) && owner@ == principal@)
        && prior.admin == Some(admin) && !prior.has_kind;
    let live = prior.expires_at > at;
    &&& prior.query_match matches Err(error) ==> result == Err(error)
    &&& prior.query_match.is_ok() ==> {
        &&& result == Err(MetricsError::Unavailable) <==>
            !identity || (live && prior.status is Failed && !refresh)
        &&& result == Ok(OnDemandJob::Reuse) <==>
            identity && live && (prior.status is Pending || (prior.status is Ready && !refresh))
        &&& result == Ok(OnDemandJob::Start) <==>
            identity && (!live || (refresh && !(prior.status is Pending)))
        &&& result.is_ok() || result == Err(MetricsError::Unavailable)
    }
}

pub open spec fn on_demand_retry_rule(attempt: u8, error: &MetricsError, delay: Option<u64>) -> bool {
    &&& delay == Some(25) <==> *error is Unavailable && attempt == 0
    &&& delay == Some(50) <==> *error is Unavailable && attempt == 1
    &&& delay.is_none() <==> !(*error is Unavailable) || attempt >= 2
    &&& delay.is_some() ==> delay == Some(25) || delay == Some(50)
}

pub open spec fn on_demand_presentation_rule(
    status: &ReportStatus,
    expires_at: u64,
    at: u64,
    freshness: u64,
    report_id: &str,
    result: Result<OnDemandPresentation<'_>>,
) -> bool {
    let refused = status is Failed || (status is Ready && expires_at < REPORT_TTL_SECONDS);
    &&& result == Err(MetricsError::Unavailable) <==> refused
    &&& result.is_ok() <==> !refused
    &&& result matches Ok(view) ==> {
        &&& status is Pending ==> (view.completed_at.is_none() && !view.stale
            && view.state is Pending && view.report_id == Some(report_id) && view.retry_after_seconds == 2)
        &&& status is Ready ==> (view.completed_at matches Some(completed)
            && completed as int + REPORT_TTL_SECONDS == expires_at
            && (view.stale <==> (if at >= completed { at as int - completed } else { 0 }) >= freshness)
            && view.state is Idle && view.report_id.is_none() && view.retry_after_seconds == 0)
    }
}

}
