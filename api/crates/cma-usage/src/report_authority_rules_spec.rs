verus! {

use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn receipt_owner_rule(
    retained: &str, live: Option<Option<&str>>, accepted: bool,
) -> bool {
    accepted <==> (live.is_none()
        || (live matches Some(Some(owner)) && owner.spec_bytes() == retained.spec_bytes()))
}

pub open spec fn on_demand_identity_rule(
    query_matches: bool, principal: &str, admin: bool, job_principal: Option<&str>,
    job_admin: Option<bool>, has_kind: bool, accepted: bool,
) -> bool {
    !accepted <==> !query_matches || has_kind || job_admin != Some(admin)
        || !(job_principal matches Some(owner) && owner.spec_bytes() == principal.spec_bytes())
}

pub open spec fn on_demand_job_rule(
    identity_matches: bool, expires: u64, at: u64, status: JobStatus, refresh: bool, result: OnDemandJob,
) -> bool {
    match result {
        OnDemandJob::Reuse => identity_matches && expires > at
            && (status is Pending || (status is Ready && !refresh)),
        OnDemandJob::Start => identity_matches && (expires <= at || (refresh && !(status is Pending))),
        OnDemandJob::Unavailable => !identity_matches || (expires > at && status is Failed && !refresh),
    }
}

pub open spec fn on_demand_view_rule(
    status: JobStatus, expires: u64, ttl: u64, at: u64, freshness: u64, result: Option<OnDemandView>,
) -> bool {
    match result {
        None => status is Failed || (status is Ready && expires < ttl),
        Some(view) => match view.generated_at {
            None => status is Pending && !view.stale && view.retry_after_seconds == 2,
            Some(generated) => status is Ready && generated as int + ttl as int == expires as int
                && view.retry_after_seconds == 0
                && (view.stale <==> (if at >= generated { at as int - generated as int } else { 0 }) >= freshness),
        },
    }
}

}
