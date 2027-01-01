verus! {

pub open spec fn restart_dispatch_route_rule<P, E>(
    pinned: Option<P>,
    sampled: Result<i64, E>,
    cutoff_ms: i64,
    result: Result<RestartDispatch<P>, E>,
) -> bool {
    match result {
        Err(error) => sampled == Err(error),
        Ok(RestartDispatch::Rollback) => sampled matches Ok(now) && now >= cutoff_ms,
        Ok(RestartDispatch::Superseded) =>
            pinned.is_none() && (sampled matches Ok(now) && now < cutoff_ms),
        Ok(RestartDispatch::Proceed { request, sampled_at_ms }) =>
            pinned == Some(request) && sampled == Ok(sampled_at_ms) && sampled_at_ms < cutoff_ms,
    }
}

}
