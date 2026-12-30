//! Trigger interpretation of owner-scoped hosted subscription observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("subscription_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedSubscriptionFailure {
    SignInRequired,
    InactiveAccount,
    Changed,
    Unavailable,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedSubscriptionRequirement {
    Satisfied,
    Missing,
    Inactive,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedSubscriptionHandoff {
    Cancelled,
    Unavailable,
    Refused,
}

// Rule — A usable subscription is satisfied. Sign-in and inactive accounts
// have separate requirements. Other failures do not establish readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_subscription_requirement_result(failure,result)))]
pub fn hosted_subscription_requirement(
    failure: Option<HostedSubscriptionFailure>,
) -> HostedSubscriptionRequirement {
    match failure {
        None => HostedSubscriptionRequirement::Satisfied,
        Some(HostedSubscriptionFailure::SignInRequired) => HostedSubscriptionRequirement::Missing,
        Some(HostedSubscriptionFailure::InactiveAccount) => HostedSubscriptionRequirement::Inactive,
        Some(_) => HostedSubscriptionRequirement::Unknown,
    }
}

// Rule — A changed link cancels an existing handoff on poll. Unavailability
// remains a dependency failure. All other start and poll failures are refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_subscription_handoff_result(failure,poll,result)))]
pub fn hosted_subscription_handoff_failure(
    failure: HostedSubscriptionFailure,
    poll: bool,
) -> HostedSubscriptionHandoff {
    match failure {
        HostedSubscriptionFailure::Changed if poll => HostedSubscriptionHandoff::Cancelled,
        HostedSubscriptionFailure::Unavailable => HostedSubscriptionHandoff::Unavailable,
        _ => HostedSubscriptionHandoff::Refused,
    }
}
