//! Parent readiness reporting and the original claim wait slice.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_parent_progress_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLAIM_READINESS_LIMIT_NS: u128 = 180_000_000_000;

/// Rule — Take the smaller of the original remaining parent time and the
/// maximum time held by one claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_claim_wait_rule(remaining_ns, result)))]
pub fn lifecycle_claim_wait(remaining_ns: u128) -> u128 {
    remaining_ns.min(CLAIM_READINESS_LIMIT_NS)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParentProgress {
    pub sandbox: bool,
    pub credential: bool,
}

/// Rule — Report each original observation at most once. An Active Sandbox
/// also suffices for either outstanding notification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_parent_progress_rule(reported, status, runtime_observed, delivered, result)))]
pub fn lifecycle_parent_progress(
    reported: ParentProgress,
    status: SandboxStatus,
    runtime_observed: bool,
    delivered: bool,
) -> ParentProgress {
    let active = matches!(status, SandboxStatus::Active);
    ParentProgress {
        sandbox: !reported.sandbox && (runtime_observed || active),
        credential: !reported.credential && (delivered || active),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParentClaimObservation<Id, Error> {
    Ready(Id),
    Refused(Error),
    TemporarilyUnavailable(Error),
    TimedOut,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParentClaimRoute<Id, Error> {
    Ready(Id),
    Propagate(Error),
    RetryAfterClaim,
    Unavailable,
}

/// Rule — Give the final authenticated read only after the full budget expires
/// and the claim run returned transient unavailability or reached its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures parent_claim_route_rule(observation, full_budget_elapsed, route)))]
pub fn parent_claim_route<Id, Error>(
    observation: ParentClaimObservation<Id, Error>,
    full_budget_elapsed: bool,
) -> ParentClaimRoute<Id, Error> {
    match observation {
        ParentClaimObservation::Ready(id) => ParentClaimRoute::Ready(id),
        ParentClaimObservation::Refused(error) => ParentClaimRoute::Propagate(error),
        ParentClaimObservation::TemporarilyUnavailable(error) => {
            if full_budget_elapsed {
                ParentClaimRoute::RetryAfterClaim
            } else {
                ParentClaimRoute::Propagate(error)
            }
        }
        ParentClaimObservation::TimedOut => {
            if full_budget_elapsed {
                ParentClaimRoute::RetryAfterClaim
            } else {
                ParentClaimRoute::Unavailable
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParentFinalObservation<Id, Error> {
    Ready(Id),
    Refused(Error),
    TemporarilyUnavailable,
    Pending,
    TimedOut,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParentFinalRoute<Id, Error> {
    Ready(Id),
    Propagate(Error),
    ReadinessTimeout,
}

/// Rule — Keep an authenticated ready Workspace or its durable refusal.
/// An exhausted final observation reports the original readiness timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures parent_final_route_rule(observation, route)))]
pub fn parent_final_route<Id, Error>(
    observation: ParentFinalObservation<Id, Error>,
) -> ParentFinalRoute<Id, Error> {
    match observation {
        ParentFinalObservation::Ready(id) => ParentFinalRoute::Ready(id),
        ParentFinalObservation::Refused(error) => ParentFinalRoute::Propagate(error),
        ParentFinalObservation::TemporarilyUnavailable
        | ParentFinalObservation::Pending
        | ParentFinalObservation::TimedOut => ParentFinalRoute::ReadinessTimeout,
    }
}
