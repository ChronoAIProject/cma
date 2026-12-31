//! Freshness of the observed Ready reservation's proof.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_ready_age_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_READY_PROOF_AGE_SECONDS: u64 = 45;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparedReadyAge {
    Fresh,
    Refresh,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_ready_age_rule(now, updated, refresh_available, result),
))]
pub fn plan_prepared_ready_age(
    now: u64,
    updated: u64,
    refresh_available: bool,
) -> PreparedReadyAge {
    if updated > now {
        return PreparedReadyAge::Refuse;
    }
    if now - updated <= MAX_READY_PROOF_AGE_SECONDS {
        return PreparedReadyAge::Fresh;
    }
    if refresh_available {
        PreparedReadyAge::Refresh
    } else {
        PreparedReadyAge::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedReceiverObservation<T> {
    Unread,
    Missing,
    Held { fence: u64, token: T },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedReadyClaimStep<T> {
    RefuseProof,
    ReadLease,
    Busy,
    ReadReceiver,
    RefuseReceiver,
    Refresh,
    Claim { fence: u64, token: T },
}

/// Plan the next observation or disposition for a matching Ready reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_ready_claim_step_rule(proof, now, lease_until, receiver, result),
))]
pub fn plan_prepared_ready_claim_step<T>(
    proof: PreparedReadyAge,
    now: u64,
    lease_until: Option<u64>,
    receiver: PreparedReceiverObservation<T>,
) -> PreparedReadyClaimStep<T> {
    use PreparedReadyClaimStep::*;
    if matches!(proof, PreparedReadyAge::Refuse) {
        return RefuseProof;
    }
    let Some(lease_until) = lease_until else {
        return ReadLease;
    };
    if lease_until > now {
        return Busy;
    }
    match receiver {
        PreparedReceiverObservation::Unread => ReadReceiver,
        PreparedReceiverObservation::Missing => RefuseReceiver,
        PreparedReceiverObservation::Held { fence, token } => {
            if matches!(proof, PreparedReadyAge::Refresh) {
                Refresh
            } else {
                Claim { fence, token }
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedReadyRefresh<T> {
    Keep(T),
    Record,
}

/// Retain the first refresh found in the established reservation order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures first_prepared_refresh_rule(previous, result),
))]
pub fn first_prepared_refresh<T>(previous: Option<T>) -> PreparedReadyRefresh<T> {
    match previous {
        Some(refresh) => PreparedReadyRefresh::Keep(refresh),
        None => PreparedReadyRefresh::Record,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedReadySearch<T, R> {
    Refresh(T),
    Busy,
    Miss(R),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures finish_prepared_ready_search_rule(first_refresh, busy, last_miss, result),
))]
pub fn finish_prepared_ready_search<T, R>(
    first_refresh: Option<T>,
    busy: bool,
    last_miss: R,
) -> PreparedReadySearch<T, R> {
    if let Some(refresh) = first_refresh {
        return PreparedReadySearch::Refresh(refresh);
    }
    if busy {
        PreparedReadySearch::Busy
    } else {
        PreparedReadySearch::Miss(last_miss)
    }
}
