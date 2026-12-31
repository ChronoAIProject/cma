//! Decide what the stored dispatch and the pool claim of a cold Create prove.

use crate::create_rollback::create_allocation_dispatch::rules::ColdDispatchRefusal;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("cold_allocation_rules_spec.rs");

/// Where a cold Create without a runtime is confirmed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnboundRoute {
    Refuse,
    Rollback,
    Executing,
}

/// Rule — An operation that is no cold Create has no dispatch. A fence or a generation that the store cannot hold stays its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures own_dispatch_rule(qualified, own)))]
pub fn own_dispatch<D>(
    qualified: Result<D, ColdDispatchRefusal>,
) -> Result<Option<D>, ColdDispatchRefusal> {
    match qualified {
        Ok(dispatch) => Ok(Some(dispatch)),
        Err(ColdDispatchRefusal::Invalid) => Ok(None),
        Err(damaged) => Err(damaged),
    }
}

/// Rule — A rollback is confirmed on its own path, and only for a claimed Sandbox with a valid cold dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    requires phase is FencingRollback && owner_epoch != 0 ==> dispatch_is_valid.requires(()) && one_late(dispatch_is_valid),
    ensures unbound_route_rule(phase, owner_epoch, dispatch_is_valid, route)
))]
pub fn unbound_route(
    phase: OpExecPhase,
    owner_epoch: u64,
    dispatch_is_valid: impl FnOnce() -> bool,
) -> UnboundRoute {
    match phase {
        OpExecPhase::Executing => UnboundRoute::Executing,
        OpExecPhase::FencingRollback => {
            if owner_epoch != 0 && dispatch_is_valid() {
                UnboundRoute::Rollback
            } else {
                UnboundRoute::Refuse
            }
        }
    }
}

/// Rule — Only an executing Create of a claimed Sandbox reads its own dispatch marker.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures allocation_read_rule(owner_epoch, phase, read)))]
pub fn allocation_is_read(owner_epoch: u64, phase: OpExecPhase) -> bool {
    owner_epoch != 0 && matches!(phase, OpExecPhase::Executing)
}

/// The dispatch marker that the held row shows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredMarker<D> {
    Missing,
    Document(D),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdAllocation {
    Undispatched,
    Recorded,
}

/// Rule — A missing marker is undispatched. Both historical forms are recorded. Every other value is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(allocation =>
    requires stored matches StoredMarker::Document(marker) ==>
        same.requires((marker, plain)) && same.requires((marker, journaled)),
        single_answer(same),
    ensures cold_allocation_rule(stored, plain, journaled, same, allocation)
))]
pub fn cold_allocation<D: Copy>(
    stored: StoredMarker<D>,
    plain: D,
    journaled: D,
    same: impl Fn(D, D) -> bool,
) -> Result<ColdAllocation, ()> {
    match stored {
        StoredMarker::Missing => Ok(ColdAllocation::Undispatched),
        StoredMarker::Document(marker) => {
            if same(marker, plain) || same(marker, journaled) {
                Ok(ColdAllocation::Recorded)
            } else {
                Err(())
            }
        }
        StoredMarker::Other => Err(()),
    }
}

/// Rule — The first send needs a held row that records no dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures first_send_rule(observed, open)))]
pub fn first_send_is_open(observed: Option<ColdAllocation>) -> bool {
    matches!(observed, Some(ColdAllocation::Undispatched))
}

/// Rule — The provider is reconciled only for a held row that records the dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures recorded_send_rule(observed, recorded)))]
pub fn send_is_recorded(observed: Option<ColdAllocation>) -> bool {
    matches!(observed, Some(ColdAllocation::Recorded))
}

/// Rule — No pool claim was sent only when neither its lease nor its cleanup debt exists. The debt is not read beside a lease.
#[cfg_attr(verus_keep_ghost, verus_spec(absent => ensures claim_absent_rule(lease_exists, debt_exists, absent)))]
pub fn claim_is_absent(lease_exists: bool, debt_exists: Option<bool>) -> bool {
    !lease_exists && matches!(debt_exists, Some(false))
}

/// Rule — Only a cold Create in rollback reads its claim guard.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures claim_guard_read_rule(kind, phase, read)))]
pub fn claim_guard_is_read(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(kind, MajorOpKind::ProvisionSandbox) && matches!(phase, OpExecPhase::FencingRollback)
}

/// The recorded answer of the provider to the claim request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ClaimPost<'a> {
    pub refused: Option<bool>,
    pub claim_uid: Option<&'a str>,
}

/// What is known about the one claim request of a Create in rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimFinality<U> {
    /// A journaled Create recorded no claim request before the rollback closed its dispatch.
    Unsent,
    /// The provider refused the request.
    Refused,
    /// The provider created this claim.
    Observed { claim_uid: U },
    /// The request may still arrive. A missing claim proves nothing.
    Ambiguous,
}

/// Rule — A claim is unsent only under a journaled dispatch with a current guard. A recorded refusal goes before a recorded claim.
#[cfg_attr(verus_keep_ghost, verus_spec(finality =>
    requires post is None && marker is Some ==> same.requires((marker->0, journaled)) && one_comparison(same, marker->0, journaled),
    ensures claim_finality_rule(marker, journaled, same, pre_upgrade, post, finality)
))]
pub fn claim_finality<'a, D>(
    marker: Option<D>,
    journaled: D,
    same: impl FnOnce(D, D) -> bool,
    pre_upgrade: bool,
    post: Option<ClaimPost<'a>>,
) -> ClaimFinality<&'a str> {
    let Some(post) = post else {
        let is_journaled = match marker {
            Some(stored) => same(stored, journaled),
            None => false,
        };
        return if is_journaled && !pre_upgrade {
            ClaimFinality::Unsent
        } else {
            ClaimFinality::Ambiguous
        };
    };
    match (post.refused, post.claim_uid) {
        (Some(true), _) => ClaimFinality::Refused,
        (_, Some(claim_uid)) if !claim_uid.is_empty() => ClaimFinality::Observed { claim_uid },
        _ => ClaimFinality::Ambiguous,
    }
}

/// The owner of one cleanup debt from before the guard existed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct CleanupOwner<'a> {
    pub claim_key: &'a str,
    pub sandbox_id: &'a str,
    pub is_prepared_refill: bool,
}

/// Rule — An older cleanup debt stands for the guard only when it names the claim and the Sandbox of this Create. A pool refill never does.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures cleanup_owner_rule(cleanup, claim_key, sandbox_id, own)))]
pub fn cleanup_is_own(cleanup: CleanupOwner<'_>, claim_key: &str, sandbox_id: &str) -> bool {
    cleanup.claim_key == claim_key
        && cleanup.sandbox_id == sandbox_id
        && !cleanup.is_prepared_refill
}

/// Rule — A cleanup debt needs an owner, an operation and the fence that admitted it.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures debt_origin_rule(owner, operation_id, origin_fence, valid)))]
pub fn debt_origin_is_valid(owner: &str, operation_id: &str, origin_fence: u64) -> bool {
    !owner.is_empty() && !operation_id.is_empty() && origin_fence != 0
}

/// The state of the cleanup debt after the rollback activated it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardSettlement<E> {
    NotCurrent,
    ActivatedPending,
    Pending,
    Settled(E),
}

/// What the rollback does with the settlement of its claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimAbsence {
    pub certified: bool,
    /// The cleanup worker has open work.
    pub notify: bool,
}

/// Rule — A settled cleanup proves the absence of a claim that was never created. An observed claim needs the evidence of its own UID, an ambiguous one that of some UID.
#[cfg_attr(verus_keep_ghost, verus_spec(absence =>
    requires settlement matches GuardSettlement::Settled(evidence) ==> absent_uid.requires((evidence,)) && one_absent_uid(absent_uid, evidence),
    ensures claim_absence_rule(settlement, finality, absent_uid, absence)
))]
pub fn claim_absence<E>(
    settlement: GuardSettlement<E>,
    finality: ClaimFinality<&str>,
    absent_uid: impl FnOnce(E) -> Option<String>,
) -> ClaimAbsence {
    match settlement {
        GuardSettlement::NotCurrent => ClaimAbsence {
            certified: false,
            notify: false,
        },
        GuardSettlement::ActivatedPending | GuardSettlement::Pending => ClaimAbsence {
            certified: false,
            notify: true,
        },
        GuardSettlement::Settled(evidence) => ClaimAbsence {
            certified: match (finality, absent_uid(evidence)) {
                (ClaimFinality::Unsent | ClaimFinality::Refused, _) => true,
                (ClaimFinality::Observed { claim_uid }, Some(absent)) => {
                    absent.as_str() == claim_uid
                }
                (ClaimFinality::Ambiguous, Some(absent)) => !absent.as_str().is_empty(),
                (ClaimFinality::Observed { .. } | ClaimFinality::Ambiguous, None) => false,
            },
            notify: false,
        },
    }
}
