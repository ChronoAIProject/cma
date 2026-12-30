use cma_trigger::subscription_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_hosted_subscription_requirement(failure: HostedSubscriptionFailure) {
    let sign_in = hosted_subscription_requirement(Some(HostedSubscriptionFailure::SignInRequired));
    assert(sign_in is Missing); // checks hosted_subscription_requirement_result with check_hosted_subscription_requirement in hosted_subscription_readiness_preserves_every_observed_state
    let active = hosted_subscription_requirement(None);
    assert(active is Satisfied);
    let unavailable = hosted_subscription_requirement(Some(HostedSubscriptionFailure::Unavailable));
    assert(unavailable is Unknown);
    let observed = hosted_subscription_requirement(Some(failure));
    assert(!(observed is Satisfied));
}

pub fn check_hosted_subscription_handoff() {
    let start = hosted_subscription_handoff_failure(HostedSubscriptionFailure::Changed, false);
    assert(start is Refused); // checks hosted_subscription_handoff_result with check_hosted_subscription_handoff in hosted_subscription_changed_link_cancels_only_a_poll
    let poll = hosted_subscription_handoff_failure(HostedSubscriptionFailure::Changed, true);
    assert(poll is Cancelled);
    let unavailable = hosted_subscription_handoff_failure(HostedSubscriptionFailure::Unavailable, true);
    assert(unavailable is Unavailable);
}
}
