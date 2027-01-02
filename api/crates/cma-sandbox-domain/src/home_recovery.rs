//! Authority of a retained Home before another runtime uses it.

use crate::lease::MajorOpKind;
use crate::OpExecPhase;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_recovery_spec.rs");

/// Rule — A pause notice is absent, or it has some text, at most 512 bytes and no control character.
// The byte slice supplies Verus with a length that fits in usize.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures resume_notice_rule(notice, valid)))]
pub fn resume_notice_valid(notice: Option<&str>) -> bool {
    match notice {
        Some(notice) => {
            nonblank(notice)
                && notice.as_bytes().len() <= 512
                && !notice.chars().any(
                    #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == control_character(c)))]
                    |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
                )
        }
        None => true,
    }
}

/// Rule — A retained Home names its present attachment and a source generation from one to the highest reserved one.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures home_recovery_rule(recorded, attached, source_generation, high_water, notice, valid)
))]
pub fn home_recovery_valid(
    recorded: &str,
    attached: Option<&str>,
    source_generation: u64,
    high_water: u64,
    notice: Option<&str>,
) -> bool {
    match attached {
        Some(attached) => {
            recorded == attached
                && source_generation > 0
                && source_generation <= high_water
                && resume_notice_valid(notice)
        }
        None => false,
    }
}

/// Rule — A Home keeps its claim until it is released or its cleanup starts.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures retained_claim_rule(released, pool, retained)))]
pub fn claim_is_retained(released: bool, pool: Option<(bool, bool)>) -> bool {
    match pool {
        Some((cleaned, cleanup_started)) => !released && !cleaned && !cleanup_started,
        None => !released,
    }
}

/// Rule — A pool record alone decides its claim, and only for its own request. Without a record the receipt decides.
#[cfg_attr(verus_keep_ghost, verus_spec(claim =>
    requires native_claim_has_one_answer(pool, same_request, received),
    ensures native_claim_rule(pool, same_request, received, claim)
))]
pub fn native_claim_source<C, Q>(
    pool: Option<(Option<C>, Q)>,
    same_request: impl FnOnce(&C, Q) -> bool,
    received: impl FnOnce() -> Option<C>,
) -> Option<C> {
    match pool {
        Some((Some(claim), request)) => {
            if same_request(&claim, request) {
                Some(claim)
            } else {
                None
            }
        }
        Some((None, _)) => None,
        None => received(),
    }
}

/// Rule — A received claim needs its name, UID and version, and the UID of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(named =>
    ensures received_claim_rule(name, uid, resource_version, sandbox_uid, named)
))]
pub fn received_claim_named(
    name: &str,
    uid: &str,
    resource_version: &str,
    sandbox_uid: &str,
) -> bool {
    !name.is_empty() && !uid.is_empty() && !resource_version.is_empty() && !sandbox_uid.is_empty()
}

/// Rule — Without an unpublished runtime there is nothing to stop. A recorded one must be valid and stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(stopped => ensures unpublished_runtime_rule(recorded, stopped)))]
pub fn unpublished_runtime_stopped<E>(recorded: Option<(Result<(), E>, bool)>) -> Result<bool, E> {
    match recorded {
        None => Ok(true),
        Some((Ok(()), stopped)) => Ok(stopped),
        Some((Err(error), _)) => Err(error),
    }
}

/// Rule — The current runtime is the retained one. A suspended runtime counts only without it.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures retained_runtime_rule(current, suspended, retained)))]
pub fn retained_runtime<T>(current: Option<T>, suspended: Option<T>) -> Option<T> {
    match current {
        Some(current) => Some(current),
        None => suspended,
    }
}

// Rule — A fresh Resume permit keeps the stopped Home's observed controller and provider version.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures retained_home_resume_permit_rule(stopped, proposed, accepted)))]
pub fn retained_home_resume_permit_matches(
    stopped: (&str, &str),
    proposed: (&str, &str),
) -> bool {
    stopped.0 == proposed.0 && stopped.1 == proposed.1
}

/// Rule — Only the executing Revive that the Sandbox still holds may use the Home that it recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    requires revive_home_comparisons_one_answer(kind, phase, lease, home, same_lease, same_home),
    ensures revive_home_rule(kind, phase, lease, home, same_lease, same_home, held)
))]
pub fn revive_holds_home<L, H>(
    kind: MajorOpKind,
    phase: OpExecPhase,
    lease: (Option<L>, L),
    home: (Option<H>, H),
    same_lease: impl FnOnce(L, L) -> bool,
    same_home: impl FnOnce(H, H) -> bool,
) -> bool {
    if !matches!(kind, MajorOpKind::ReviveSandbox) || !matches!(phase, OpExecPhase::Executing) {
        return false;
    }
    match (lease.0, home.0) {
        (Some(held), Some(recorded)) => same_lease(held, lease.1) && same_home(recorded, home.1),
        _ => false,
    }
}

/// Rule — A missing or unreadable attached Home cannot verify recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    observed_home_recovery_result(recorded, attached, source_generation, high_water, notice, valid),
))]
pub fn observed_home_recovery<E>(
    recorded: &str,
    attached: Option<Result<&str, E>>,
    source_generation: u64,
    high_water: u64,
    notice: Option<&str>,
) -> bool {
    match attached {
        Some(Ok(attached)) => home_recovery_valid(
            recorded,
            Some(attached),
            source_generation,
            high_water,
            notice,
        ),
        None | Some(Err(_)) => false,
    }
}

/// Rule — Keep a stored validation error. A valid but unquiesced runtime uses the supplied stop refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    home_quiescence_result(recorded, not_stopped, result),
))]
pub fn home_quiescence<E>(
    recorded: Option<(Result<(), E>, bool)>,
    not_stopped: E,
) -> Result<(), E> {
    match unpublished_runtime_stopped(recorded) {
        Ok(true) => Ok(()),
        Ok(false) => Err(not_stopped),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceivedHomeClaim<C> {
    Refused,
    ReadAuthority,
    ReadRequest(C),
    Accepted(C),
}

/// Rule — Validate the receipt before native authority, the actual claim request before its names, and return only that claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    received_home_claim_result(receipt, authority, request, result),
))]
pub fn received_home_claim<C, E>(
    receipt: Option<&Result<(), E>>,
    authority: Option<Option<(C, &str, &str, &str, &str)>>,
    request: Option<&Result<(), E>>,
) -> ReceivedHomeClaim<C> {
    use ReceivedHomeClaim::*;
    if !matches!(receipt, Some(Ok(()))) {
        return Refused;
    }
    let Some(authority) = authority else {
        return ReadAuthority;
    };
    let Some((claim, name, uid, version, sandbox_uid)) = authority else {
        return Refused;
    };
    match request {
        None => ReadRequest(claim),
        Some(Ok(())) if received_claim_named(name, uid, version, sandbox_uid) => Accepted(claim),
        _ => Refused,
    }
}

/// Rule — The exact stored receipt is usable only while the Home has not been released.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retained_home_attachment_result(released, receipt, result),
))]
pub fn retained_home_attachment<T>(released: bool, receipt: Option<T>) -> Option<T> {
    if released {
        None
    } else {
        receipt
    }
}
