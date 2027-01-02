//! Decide how a pool serves, drains and changes its status.

use crate::prepare_reconcile::pool_needs_convergence;
use crate::warm_pool::{
    validate_status_transition, LaneRelease, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    WarmPoolTransitionError, DEFAULT_SUPERSEDED_COOLDOWN_MS,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconcile_pool_policy_spec.rs");

/// A watch-backed observation of one provider pool; reading it makes no request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolObservation {
    pub matches_binding: bool,
    pub desired_replicas: u32,
    pub ready_replicas: u32,
    pub observed: bool,
    pub deleting: bool,
    /// The newest operation fence the provider resources carry.
    pub op_fence: Option<u64>,
}

/// Do not scale out the remaining provider capacity while a claim is in flight.
/// Rule — Hold a live zero resize until every active claim clears.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_scale_down_hold_rule(active_claims, observed_replicas, target_replicas, result),
))]
pub fn pool_scale_down_holds_claims(
    active_claims: u64,
    observed_replicas: Option<u32>,
    target_replicas: u32,
) -> bool {
    target_replicas == 0
        && active_claims != 0
        && matches!(observed_replicas, Some(replicas) if replicas > 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolDrainPlan {
    WaitingForClaims,
    StopSpareCreation,
    WaitingUntil(i64),
    CheckRemoval,
}

/// Schedule the next draining operation. The caller still owns permit and CAS checks.
/// Rule — Preserve spare removal, claim and lane holds, cooldown and legal edge order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_drain_plan_rule(status, active_claims, observed_replicas, pool_id, lanes,
        eligible_after_ms, now_ms, result),
))]
pub fn plan_pool_drain(
    status: WarmPoolStatus,
    active_claims: u64,
    observed_replicas: Option<u32>,
    pool_id: &str,
    lanes: &[LaneRelease],
    eligible_after_ms: Option<i64>,
    now_ms: i64,
) -> PoolDrainPlan {
    if matches!(observed_replicas, Some(replicas) if replicas > 0) {
        if pool_scale_down_holds_claims(active_claims, observed_replicas, 0) {
            return PoolDrainPlan::WaitingForClaims;
        }
        return PoolDrainPlan::StopSpareCreation;
    }
    if active_claims != 0 {
        return PoolDrainPlan::WaitingForClaims;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= lanes@.len(),
            !(observed_replicas matches Some(replicas) && replicas > 0),
            active_claims == 0,
            forall |i: int| 0 <= i < index ==> !(#[trigger] lane_references_pool(&lanes@[i], pool_id)),
        decreases lanes@.len() - index,
    ))]
    while index < lanes.len() {
        if lanes[index].is_pool_referenced(pool_id) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(lane_references_pool(&lanes@[index as int], pool_id));
                assert(exists |i: int| 0 <= i < lanes@.len()
                    && #[trigger] lane_references_pool(&lanes@[i], pool_id));
            }
            return PoolDrainPlan::WaitingForClaims;
        }
        index += 1;
    }
    if let Some(eligible_at) = eligible_after_ms {
        if now_ms < eligible_at {
            return PoolDrainPlan::WaitingUntil(eligible_at);
        }
    }
    match validate_status_transition(status, WarmPoolStatus::Removing, active_claims) {
        Ok(()) => PoolDrainPlan::CheckRemoval,
        Err(_) => PoolDrainPlan::WaitingForClaims,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolStatusWrite {
    Fenced(u64),
    Retire { held_fence: u64, durable_fence: u64 },
    Unfenced { fence_lane_activation: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolStatusWritePlan {
    pub require_no_claims: bool,
    pub clear_replicas: bool,
    /// Removal waits until no admitted provider reconcile is recorded.
    pub require_no_permit: bool,
    pub write: PoolStatusWrite,
}

/// Check exact revision and phase before projecting the fields of a legal transition.
/// Rule — Match the predecessor, keep the legal transition error and name the guards and fields of the status write.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_status_write_plan_rule(current, revision, expected_revision, from, to,
        held_fence, durable_fence, result),
))]
pub fn plan_pool_status_write(
    current: &WarmPoolTarget,
    revision: u64,
    expected_revision: u64,
    from: WarmPoolStatus,
    to: WarmPoolStatus,
    held_fence: Option<u64>,
    durable_fence: u64,
) -> Result<Option<PoolStatusWritePlan>, WarmPoolTransitionError> {
    use WarmPoolStatus::*;

    let matches_from = match current.status {
        Preparing => matches!(from, Preparing),
        Active => matches!(from, Active),
        Draining => matches!(from, Draining),
        Removing => matches!(from, Removing),
        Retired => matches!(from, Retired),
    };
    if revision != expected_revision || !matches_from {
        return Ok(None);
    }
    validate_status_transition(from, to, current.active_claims)?;
    let write = match held_fence {
        Some(held) if matches!(to, WarmPoolStatus::Retired) => PoolStatusWrite::Retire {
            held_fence: held,
            durable_fence: if held > durable_fence {
                held
            } else {
                durable_fence
            },
        },
        Some(held) => PoolStatusWrite::Fenced(held),
        None => PoolStatusWrite::Unfenced {
            fence_lane_activation: matches!(current.mode, WarmPoolMode::LaneDefault)
                && matches!(to, WarmPoolStatus::Active),
        },
    };
    Ok(Some(PoolStatusWritePlan {
        require_no_claims: to.requires_zero_active_claims(),
        clear_replicas: matches!(
            to,
            WarmPoolStatus::Draining | WarmPoolStatus::Removing | WarmPoolStatus::Retired
        ),
        require_no_permit: matches!(to, WarmPoolStatus::Removing | WarmPoolStatus::Retired),
        write,
    }))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateWithdrawal {
    InvalidId,
    ReadLane,
    Refuse,
    Fenced(u64),
    AtReleaseSequence(u64),
}

/// Select the exact lane mutation after matching the candidate and its release authority.
/// Rule — Match the existing candidate and exact release authority before lane withdrawal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures candidate_withdrawal_rule(lane, expected_seq, expected_fence, pool_id,
        require_expired, now_ms, result),
))]
pub fn plan_candidate_withdrawal(
    lane: Option<&LaneRelease>,
    expected_seq: Option<u64>,
    expected_fence: Option<u64>,
    pool_id: &str,
    require_expired: bool,
    now_ms: i64,
) -> CandidateWithdrawal {
    if pool_id.is_empty() {
        return CandidateWithdrawal::InvalidId;
    }
    let Some(lane) = lane else {
        return CandidateWithdrawal::ReadLane;
    };
    if matches!(expected_seq, Some(seq) if seq != lane.release_seq) {
        return CandidateWithdrawal::Refuse;
    }
    let Some(candidate) = &lane.candidate else {
        return CandidateWithdrawal::Refuse;
    };
    if candidate.pool_id.as_str() != pool_id || (require_expired && !candidate.is_expired(now_ms)) {
        return CandidateWithdrawal::Refuse;
    }
    match expected_fence {
        Some(fence) => CandidateWithdrawal::Fenced(fence),
        None => CandidateWithdrawal::AtReleaseSequence(lane.release_seq),
    }
}

/// A withdrawn candidate can enter draining only from Preparing or Active.
/// Rule — Drain only eligible candidate states with the exact greatest installed fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures withdrawn_candidate_drain_rule(status, held_fence, durable_fence, result),
))]
pub fn plan_withdrawn_candidate_drain(
    status: WarmPoolStatus,
    held_fence: Option<u64>,
    durable_fence: u64,
) -> Option<(WarmPoolStatus, u64)> {
    if !matches!(status, WarmPoolStatus::Preparing | WarmPoolStatus::Active) {
        return None;
    }
    let fence = match held_fence {
        Some(held) if held > durable_fence => held,
        _ => durable_fence,
    };
    Some((status, fence))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolServePlan {
    ExpiredIdle(i64),
    WaitingForClaims,
    Resize,
    IdleUntil(i64),
    Steady,
}

/// Select the next serving pass effect before the caller checks provider custody.
/// Rule — Choose expired idle work before ordinary convergence, holding zero resize for concurrent claims.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_serve_plan_rule(target, bound, reconcile_requested, replicas, now_ms, result),
))]
pub fn plan_pool_serve(
    target: &WarmPoolTarget,
    bound: bool,
    reconcile_requested: bool,
    replicas: Option<u32>,
    now_ms: i64,
) -> PoolServePlan {
    let idle_deadline = target.cold_idle_deadline_ms();
    if matches!(idle_deadline, Some(deadline) if now_ms >= deadline) {
        return PoolServePlan::ExpiredIdle(now_ms);
    }
    if pool_needs_convergence(
        bound,
        target.op_lease.is_some(),
        reconcile_requested,
        replicas,
        target.target_replicas,
    ) {
        if pool_scale_down_holds_claims(target.active_claims, replicas, target.target_replicas) {
            return PoolServePlan::WaitingForClaims;
        }
        return PoolServePlan::Resize;
    }
    match idle_deadline {
        Some(deadline) => PoolServePlan::IdleUntil(deadline),
        None => PoolServePlan::Steady,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolReconcileStage {
    DrainLegacy,
    Prepare,
    Serve,
    Drain,
    Remove,
    Steady,
}

/// Choose the stage allowed by the durable pool lifecycle.
/// Rule — Select the exact lifecycle stage from stored mode and status.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_reconcile_stage_rule(mode, status, result),
))]
pub fn pool_reconcile_stage(mode: WarmPoolMode, status: WarmPoolStatus) -> PoolReconcileStage {
    use PoolReconcileStage::*;
    if matches!(mode, WarmPoolMode::OperatorCustom)
        && matches!(status, WarmPoolStatus::Preparing | WarmPoolStatus::Active)
    {
        return DrainLegacy;
    }
    match status {
        WarmPoolStatus::Preparing => Prepare,
        WarmPoolStatus::Active => Serve,
        WarmPoolStatus::Draining => Drain,
        WarmPoolStatus::Removing => Remove,
        WarmPoolStatus::Retired => Steady,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainClaimDiagnosticPlan {
    Skip,
    ObserveWait,
    ReadOnce,
}

/// Only a draining pool still holding claims may be sampled after the cooldown.
/// Rule — Read a still-claimed draining pool once the earliest wait exceeds cooldown.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures drain_claim_diagnostic_rule(status, active_claims, first_wait_ms, retire_eligible_after_ms,
        now_ms, result),
))]
pub fn plan_drain_claim_diagnostic(
    status: WarmPoolStatus,
    active_claims: u64,
    first_wait_ms: Option<i64>,
    retire_eligible_after_ms: Option<i64>,
    now_ms: i64,
) -> DrainClaimDiagnosticPlan {
    if !matches!(status, WarmPoolStatus::Draining) || active_claims == 0 {
        return DrainClaimDiagnosticPlan::Skip;
    }
    let Some(first) = first_wait_ms else {
        return DrainClaimDiagnosticPlan::ObserveWait;
    };
    let since = match retire_eligible_after_ms {
        Some(durable) if durable < first => durable,
        _ => first,
    };
    if (now_ms as i128) - (since as i128) > DEFAULT_SUPERSEDED_COOLDOWN_MS as i128 {
        DrainClaimDiagnosticPlan::ReadOnce
    } else {
        DrainClaimDiagnosticPlan::Skip
    }
}
