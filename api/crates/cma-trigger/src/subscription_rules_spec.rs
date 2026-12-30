verus! {

pub open spec fn hosted_subscription_requirement_result(
    failure: Option<HostedSubscriptionFailure>, result: HostedSubscriptionRequirement,
) -> bool {
    let missing = failure == Some(HostedSubscriptionFailure::SignInRequired);
    let inactive = failure == Some(HostedSubscriptionFailure::InactiveAccount);
    &&& (result is Satisfied) == (failure is None)
    &&& (result is Missing) == missing
    &&& (result is Inactive) == inactive
    &&& (result is Unknown) == (failure is Some && !missing && !inactive)
}

pub open spec fn hosted_subscription_handoff_result(
    failure: HostedSubscriptionFailure, poll: bool, result: HostedSubscriptionHandoff,
) -> bool {
    let cancelled = (failure is Changed) && poll;
    &&& (result is Cancelled) == cancelled
    &&& (result is Unavailable) == (failure is Unavailable)
    &&& (result is Refused) == (!cancelled && !(failure is Unavailable))
}
}
