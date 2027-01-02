//! Qualify the detached Home of an adopted pool Claim during retirement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_detached_publication_spec.rs");

/// Rule — A retained detached authority can be inspected only under an adopted Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures detached_claim_result(&claim, stored, &route)))]
pub fn detached_claim<T>(claim: Option<T>, stored: bool) -> Result<Option<T>, ()> {
    match claim {
        Some(claim) => Ok(Some(claim)),
        None if stored => Err(()),
        None => Ok(None),
    }
}

/// Rule — Match the decoded allocation to the name derived from the original Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures detached_allocation_result(&observed, expected, matches)))]
pub fn detached_allocation<E>(observed: Result<&str, E>, expected: &str) -> bool {
    matches!(observed, Ok(allocation) if allocation == expected)
}

/// Rule — Only a receipt with the exact adopted Claim name can occupy a published Home position.
#[cfg_attr(verus_keep_ghost, verus_spec(candidate =>
    ensures detached_published_candidate_result(&home, &receipt, claim, &candidate),
))]
pub fn detached_published_candidate<'a, H, R>(
    home: H,
    receipt: Option<(R, Option<&'a str>)>,
    claim: &str,
) -> Option<(H, R)> {
    match receipt {
        Some((receipt, Some(name))) if name == claim => Some((home, receipt)),
        _ => None,
    }
}

/// Rule — Propagate the current Home validation failure before refusing a duplicate published Home.
#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    ensures detached_published_fold_result(&previous, &candidate, &validation, &duplicate, &retained),
))]
pub fn detached_published_fold<T, E>(
    previous: Option<T>,
    candidate: T,
    validation: Result<(), E>,
    duplicate: E,
) -> Result<T, E> {
    validation?;
    if previous.is_some() {
        Err(duplicate)
    } else {
        Ok(candidate)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DetachedPublication<Published, Primary> {
    VerifyPublished(Published),
    CheckPrimary(Primary),
    Publish,
}

/// Rule — A matching published Home takes precedence over a receiptless primary.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures detached_publication_route_result(&published, &primary, &route),
))]
pub fn detached_publication_route<Published, Primary>(
    published: Option<Published>,
    primary: Option<Primary>,
) -> DetachedPublication<Published, Primary> {
    match (published, primary) {
        (Some(published), _) => DetachedPublication::VerifyPublished(published),
        (None, Some(primary)) => DetachedPublication::CheckPrimary(primary),
        (None, None) => DetachedPublication::Publish,
    }
}

/// Rule — Reuse a published Home only if the original request and complete receipt agree.
#[cfg_attr(verus_keep_ghost, verus_spec(replay =>
    requires detached_published_replay_answers(request, &receipt, same_receipt),
    ensures detached_published_replay_result(request, &receipt, same_receipt, replay),
))]
pub fn detached_published_replay<R>(
    request: bool,
    receipt: Option<R>,
    same_receipt: impl FnOnce(R) -> bool,
) -> bool {
    request
        && match receipt {
            Some(receipt) => same_receipt(receipt),
            None => false,
        }
}

/// Rule — A primary may be filled only when the exact request has no published receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(compatible =>
    ensures detached_primary_compatible_result(request, &receipt, compatible),
))]
pub fn detached_primary_compatible<R>(request: bool, receipt: Option<R>) -> bool {
    request && receipt.is_none()
}
