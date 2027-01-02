//! When a Create whose only credential dispatch has no answer may be rolled back.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::operation_claim_rules::LostIssuance;

#[cfg(verus_keep_ghost)]
include!("lost_create_rules_spec.rs");

/// The Create that lost the answer of its credential dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LostCreate<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    /// The key under which this Create may ask for its credential.
    pub request_key: &'a str,
    pub member: &'a str,
    pub origin_fence: u64,
    pub fence: u64,
    pub lost: LostIssuance,
}

/// The credential columns of the Sandbox row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LostCreateParent<'a> {
    pub sandbox: &'a str,
    pub managed: bool,
    pub next_generation: Option<u64>,
    pub current: bool,
    pub pending: bool,
}

/// Rule — Only the readable row of this Sandbox, with a managed credential that was never issued, can have lost its first dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures lost_create_parent_rule(sandbox, parent, admitted)))]
pub fn lost_create_parent<T>(
    sandbox: &str,
    parent: Option<(LostCreateParent<'_>, T)>,
) -> Option<T> {
    let (parent, row) = parent?;
    if parent.sandbox == sandbox
        && parent.managed
        && parent.next_generation == Some(1)
        && !parent.current
        && !parent.pending
    {
        Some(row)
    } else {
        None
    }
}

/// The stored intent of the credential dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LostIntent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub request_key: &'a str,
    pub generation: u64,
    pub fence: u64,
    pub holder: &'a str,
    /// The dispatch has neither an accepted nor a refused answer.
    pub unknown: bool,
    /// Provider and digest of the recorded request. An old worker recorded none.
    pub request: Option<(&'a str, &'a str)>,
}

/// The recorded request whose answer was lost, with the member that sent it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LostRequest<'a> {
    pub holder: &'a str,
    pub provider: &'a str,
    pub digest: &'a str,
}

/// Rule — The intent must be the unanswered first request of this exact Create with a recorded digest. A successor ends only the dispatch of another holder under an older fence.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures lost_create_intent_rule(create, intent, request)))]
pub fn lost_create_intent<'a>(
    create: LostCreate<'_>,
    intent: Option<LostIntent<'a>>,
) -> Option<LostRequest<'a>> {
    let intent = intent?;
    let successor = match create.lost {
        LostIssuance::Predecessor => create.fence > intent.fence && intent.holder != create.member,
        LostIssuance::Settled => true,
    };
    if intent.sandbox == create.sandbox
        && intent.owner == create.owner
        && intent.request_key == create.request_key
        && intent.generation == 1
        && intent.fence == create.origin_fence
        && !intent.holder.is_empty()
        && intent.unknown
        && successor
    {
        let (provider, digest) = intent.request?;
        Some(LostRequest {
            holder: intent.holder,
            provider,
            digest,
        })
    } else {
        None
    }
}

/// How the read of the mint guard was refused, each refusal by its own name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardReadError<E> {
    Invalid,
    StaleFence,
    Superseded,
    Missing,
    DuplicateConflict,
    Driver(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardRead<T, E> {
    Row(T),
    Driver(E),
    Malformed,
    Superseded,
}

/// Rule — A driver error and a guard that cannot be read are reported. Every other refused read of the guard ends the rollback as superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures lost_create_guard_read_rule(read, answer)))]
pub fn guard_read<T, E>(read: Result<T, GuardReadError<E>>) -> GuardRead<T, E> {
    match read {
        Ok(row) => GuardRead::Row(row),
        Err(GuardReadError::Driver(error)) => GuardRead::Driver(error),
        Err(GuardReadError::Invalid) => GuardRead::Malformed,
        Err(_) => GuardRead::Superseded,
    }
}

/// Rule — The Sandbox row must name this exact guard.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures lost_create_guard_rule(expected, recorded, named)))]
pub fn lost_create_guard(expected: &str, recorded: Option<&str>) -> bool {
    match recorded {
        Some(recorded) => recorded == expected,
        None => false,
    }
}

/// Rule — The guard must still be pending without a resolution and hold the recorded request.
#[cfg_attr(verus_keep_ghost, verus_spec(pending => ensures lost_create_pending_rule(status, resolved, prepared, request, pending)))]
pub fn lost_create_pending(
    status: Option<&str>,
    resolved: bool,
    prepared: Option<(&str, &str)>,
    request: LostRequest<'_>,
) -> bool {
    let (Some(status), Some(prepared)) = (status, prepared) else {
        return false;
    };
    status == "guard_pending"
        && !resolved
        && prepared.0 == request.provider
        && prepared.1 == request.digest
}

/// Rule — The guard must name the holder of the intent, under a fence of this Create. A successor ends only the guard of another member under an older fence.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures lost_create_issuer_rule(create, request, issuer, fence, proved)))]
pub fn lost_create_issuer(
    create: LostCreate<'_>,
    request: LostRequest<'_>,
    issuer: Option<&str>,
    fence: Option<i64>,
) -> bool {
    let (Some(issuer), Some(fence)) = (issuer, fence) else {
        return false;
    };
    if fence < 0 {
        return false;
    }
    let fence = fence as u64;
    let successor = match create.lost {
        LostIssuance::Predecessor => issuer != create.member && fence != create.fence,
        LostIssuance::Settled => true,
    };
    !issuer.is_empty()
        && issuer == request.holder
        && create.origin_fence <= fence
        && fence <= create.fence
        && successor
}

/// Rule — A stored credential proves that the dispatch succeeded, so the Create is kept.
#[cfg_attr(verus_keep_ghost, verus_spec(rolls_back => ensures lost_create_unissued_rule(stored, rolls_back)))]
pub fn lost_create_unissued(stored: bool) -> bool {
    !stored
}
