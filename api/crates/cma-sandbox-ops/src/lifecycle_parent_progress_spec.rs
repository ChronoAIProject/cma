verus! {

pub open spec fn lifecycle_claim_wait_rule(remaining_ns: u128, result: u128) -> bool {
    &&& result <= remaining_ns
    &&& result <= 180_000_000_000
    &&& result == remaining_ns || result == 180_000_000_000
}

pub open spec fn lifecycle_parent_progress_rule(
    reported: ParentProgress,
    status: SandboxStatus,
    runtime_observed: bool,
    delivered: bool,
    result: ParentProgress,
) -> bool {
    &&& (result.sandbox <==> !reported.sandbox && (status is Active || runtime_observed))
    &&& (result.credential <==> !reported.credential && (status is Active || delivered))
}


pub open spec fn parent_claim_route_rule<Id, Error>(
    observation: ParentClaimObservation<Id, Error>,
    full_budget_elapsed: bool,
    route: ParentClaimRoute<Id, Error>,
) -> bool {
    match route {
        ParentClaimRoute::Ready(id) => observation == ParentClaimObservation::Ready(id),
        ParentClaimRoute::Propagate(error) => observation == ParentClaimObservation::Refused(error)
            || (!full_budget_elapsed && observation == ParentClaimObservation::TemporarilyUnavailable(error)),
        ParentClaimRoute::RetryAfterClaim =>
            full_budget_elapsed && (observation is TimedOut || observation is TemporarilyUnavailable),
        ParentClaimRoute::Unavailable => !full_budget_elapsed && observation is TimedOut,
    }
}

pub open spec fn parent_final_route_rule<Id, Error>(
    observation: ParentFinalObservation<Id, Error>,
    route: ParentFinalRoute<Id, Error>,
) -> bool {
    match route {
        ParentFinalRoute::Ready(id) => observation == ParentFinalObservation::Ready(id),
        ParentFinalRoute::Propagate(error) => observation == ParentFinalObservation::Refused(error),
        ParentFinalRoute::ReadinessTimeout => observation is TemporarilyUnavailable
            || observation is Pending || observation is TimedOut,
    }
}

}
