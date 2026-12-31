#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_creation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures home_recovered_claim_rule(deleting, allowed)))]
pub fn home_recovered_claim_allowed(deleting: bool) -> bool {
    !deleting
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomePostDispatch<T> {
    Prepared(T),
    Ordinary,
}

#[cfg_attr(verus_keep_ghost, verus_spec(dispatch => ensures home_post_dispatch_rule(prepared, dispatch)))]
pub fn home_post_dispatch<T>(prepared: Option<T>) -> HomePostDispatch<T> {
    match prepared {
        Some(request) => HomePostDispatch::Prepared(request),
        None => HomePostDispatch::Ordinary,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeClaimRoute<T> {
    Create,
    Recover(T),
    AlreadyPresent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures home_claim_route_rule(existing, require_ack, route)))]
pub fn home_claim_route<T>(existing: Option<T>, require_ack: bool) -> HomeClaimRoute<T> {
    match (existing, require_ack) {
        (None, _) => HomeClaimRoute::Create,
        (Some(claim), false) => HomeClaimRoute::Recover(claim),
        (Some(_), true) => HomeClaimRoute::AlreadyPresent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomePostRoute<T, E> {
    Acknowledged(T),
    CheckForRecovery(E),
    Rejected(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures home_post_route_rule(response, require_ack, route)))]
pub fn home_post_route<T, E>(response: Result<T, E>, require_ack: bool) -> HomePostRoute<T, E> {
    match (response, require_ack) {
        (Ok(claim), _) => HomePostRoute::Acknowledged(claim),
        (Err(error), false) => HomePostRoute::CheckForRecovery(error),
        (Err(error), true) => HomePostRoute::Rejected(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeReceiptRoute<'a> {
    WithoutReceipt,
    WithReceipt {
        operation: &'a str,
        version: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures home_receipt_route_rule(
    deleting, operation, requested_marker, observed_marker, version, route
)))]
pub fn home_receipt_route<'a>(
    deleting: bool,
    operation: Option<&'a str>,
    requested_marker: Option<&str>,
    observed_marker: Option<&str>,
    version: Option<&'a str>,
) -> Option<HomeReceiptRoute<'a>> {
    if deleting {
        return None;
    }
    let Some(operation) = operation else {
        return Some(HomeReceiptRoute::WithoutReceipt);
    };
    let matches = match (requested_marker, observed_marker) {
        (None, None) => true,
        (Some(requested), Some(observed)) => requested == observed,
        _ => false,
    };
    if !matches {
        return None;
    }
    match version {
        Some(version) => Some(HomeReceiptRoute::WithReceipt { operation, version }),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeRecovery<T, PostError, ReadError> {
    Existing(T),
    PostFailed(PostError),
    ReadFailed(ReadError),
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures home_recovery_result_rule(
    observed, post_error, route
)))]
pub fn home_recovery_result<T, P, R>(
    observed: Result<Option<T>, R>,
    post_error: P,
) -> HomeRecovery<T, P, R> {
    match observed {
        Ok(Some(claim)) => HomeRecovery::Existing(claim),
        Ok(None) => HomeRecovery::PostFailed(post_error),
        Err(error) => HomeRecovery::ReadFailed(error),
    }
}
