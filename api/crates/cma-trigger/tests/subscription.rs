use cma_trigger::subscription_rules::{
    hosted_subscription_handoff_failure, hosted_subscription_requirement,
    HostedSubscriptionFailure, HostedSubscriptionHandoff, HostedSubscriptionRequirement,
};

#[test]
fn hosted_subscription_readiness_preserves_every_observed_state() {
    use HostedSubscriptionFailure as Failure;
    use HostedSubscriptionRequirement as Requirement;

    for (observation, expected) in [
        (None, Requirement::Satisfied),
        (Some(Failure::SignInRequired), Requirement::Missing),
        (Some(Failure::InactiveAccount), Requirement::Inactive),
        (Some(Failure::Changed), Requirement::Unknown),
        (Some(Failure::Unavailable), Requirement::Unknown),
        (Some(Failure::Other), Requirement::Unknown),
    ] {
        assert_eq!(hosted_subscription_requirement(observation), expected);
    }
}

#[test]
fn hosted_subscription_changed_link_cancels_only_a_poll() {
    use HostedSubscriptionFailure as Failure;
    use HostedSubscriptionHandoff as Handoff;

    for (failure, start, poll) in [
        (Failure::Changed, Handoff::Refused, Handoff::Cancelled),
        (
            Failure::Unavailable,
            Handoff::Unavailable,
            Handoff::Unavailable,
        ),
        (Failure::SignInRequired, Handoff::Refused, Handoff::Refused),
        (Failure::InactiveAccount, Handoff::Refused, Handoff::Refused),
        (Failure::Other, Handoff::Refused, Handoff::Refused),
    ] {
        assert_eq!(hosted_subscription_handoff_failure(failure, false), start);
        assert_eq!(hosted_subscription_handoff_failure(failure, true), poll);
    }
}
