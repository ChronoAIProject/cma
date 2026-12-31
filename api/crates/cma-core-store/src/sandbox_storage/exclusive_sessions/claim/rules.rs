//! Pure decisions around one exclusive desktop claim.

use cma_kit_mongo::transactions::CommitResolution;
use cma_types::nonblank;

use crate::sandbox_storage::desktop_lease_evidence::rules::MAX_SESSION_ID_BYTES;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The identity that a renewal must keep.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimIdentity<'a> {
    pub sandbox: &'a str,
    pub session: &'a str,
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
}

/// The lease that a renewal presents, with the answer of its own validator.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreviousClaim<'a> {
    pub valid: bool,
    pub identity: ClaimIdentity<'a>,
}

/// Rule — A claim names a bounded target. A renewal also presents a valid lease of the same Sandbox, session, runtime and boot.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exclusive_claim_request_rule(requested, previous, invalid, conflict, result)))]
pub fn exclusive_claim_request<R>(
    requested: ClaimIdentity<'_>,
    previous: Option<PreviousClaim<'_>>,
    invalid: R,
    conflict: R,
) -> Result<(), R> {
    if !nonblank(requested.sandbox)
        || !nonblank(requested.session)
        || requested.session.as_bytes().len() > MAX_SESSION_ID_BYTES
    {
        return Err(invalid);
    }
    let Some(previous) = previous else {
        return Ok(());
    };
    let same_boot = match (previous.identity.boot, requested.boot) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    if previous.valid
        && previous.identity.sandbox == requested.sandbox
        && previous.identity.session == requested.session
        && previous.identity.runtime == requested.runtime
        && same_boot
    {
        Ok(())
    } else {
        Err(conflict)
    }
}

/// How one claim transaction ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimEnd<T, R, E> {
    Sent(T, CommitResolution<E>),
    Refused(R),
    Driver { transient: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimStep<T, R> {
    Finished(Result<T, R>),
    Again,
}

/// Rule — Only a confirmed commit returns the lease. A claim is tried again only when the kit resolves its commit to a retry or the driver labels an earlier failure as transient. An uncertain commit is unavailable, because its unobserved lease expires.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures exclusive_claim_step_rule(end, unavailable, step)))]
pub fn exclusive_claim_step<T, R, E>(end: ClaimEnd<T, R, E>, unavailable: R) -> ClaimStep<T, R> {
    match end {
        ClaimEnd::Sent(lease, CommitResolution::Committed) => ClaimStep::Finished(Ok(lease)),
        ClaimEnd::Sent(_, CommitResolution::Retry(_)) => ClaimStep::Again,
        ClaimEnd::Sent(_, CommitResolution::Unknown(_) | CommitResolution::Failed(_)) => {
            ClaimStep::Finished(Err(unavailable))
        }
        ClaimEnd::Refused(refusal) => ClaimStep::Finished(Err(refusal)),
        ClaimEnd::Driver { transient: true } => ClaimStep::Again,
        ClaimEnd::Driver { transient: false } => ClaimStep::Finished(Err(unavailable)),
    }
}

/// Rule — A claim has eight attempts. The pause in milliseconds after each one starts at one, doubles and stays at 32.
#[cfg_attr(verus_keep_ghost, verus_spec(pause => ensures exclusive_claim_pause_rule(attempt, pause)))]
pub fn exclusive_claim_pause(attempt: usize) -> Option<u64> {
    if attempt >= 8 {
        return None;
    }
    let doublings = if attempt < 5 { attempt as u64 } else { 5 };
    Some(1u64 << doublings)
}
