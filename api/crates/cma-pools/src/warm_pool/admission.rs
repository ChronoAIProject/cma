//! Pure admission, preemption, and status-transition matrix for warm pools.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

use super::model::{WarmPoolMode, WarmPoolStatus, MAX_TARGET_REPLICAS};

/// Snapshot of a warm pool target evaluated inside its admission transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WarmPoolAdmissionState {
    pub status: WarmPoolStatus,
    pub mode: WarmPoolMode,
    /// True when this preparing pool is the sole bootstrap default for an empty lane.
    pub is_sole_bootstrap_default: bool,
    /// True when deployment configuration allows cold-fallback promotion during bootstrap.
    pub allow_cold_fallback_activation: bool,
    /// True when this active pool is currently the sole active default for its lane.
    pub is_sole_active_lane_default: bool,
    /// True when live readiness observation satisfies `ready_replicas >= target_replicas`.
    pub candidate_ready_for_promotion: bool,
    /// True when the requested resize violates the lane's minimum active replica guarantee.
    pub violates_lane_minimum_replicas: bool,
    /// Current in-flight claim lease count against this pool.
    pub active_claims: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl WarmPoolAdmissionState {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures admission_defaults(status, mode, r)))]
    pub const fn new(status: WarmPoolStatus, mode: WarmPoolMode) -> Self {
        Self {
            status,
            mode,
            is_sole_bootstrap_default: false,
            allow_cold_fallback_activation: false,
            is_sole_active_lane_default: false,
            candidate_ready_for_promotion: false,
            violates_lane_minimum_replicas: false,
            active_claims: 0,
        }
    }
}

/// Operations evaluated against the warm pool five-state concurrency matrix.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmPoolAdmissionRequest {
    /// Claim a member for a provisioning sandbox (PoolOp 2).
    Claim,
    /// Promote a staged candidate to the lane's active default (PoolOp 1).
    PromoteCandidate,
    /// Adjust desired replicas under operator control (PoolOp 4).
    Resize { target_replicas: u32 },
    /// React to a newer release candidate arriving on the same lane.
    NewCandidateArrived,
    /// Drain and retire or delete the pool (PoolOp 5 / operator delete).
    RetireOrDelete,
}

/// Deterministic decision produced by the warm pool admission matrix.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WarmPoolAdmissionDecision {
    /// Admit the operation under the pool's guarded transaction.
    Admit,
    /// Promote the sole bootstrap preparing default directly to Active and admit the claim.
    PromoteToActiveAndAdmit,
    /// Pool is still preparing and not eligible to serve claims yet.
    RejectNotReady,
    /// Pool is draining; caller must transparently re-select the current active pool.
    RerouteToCurrentActive,
    /// Fence the in-flight preparation lease and move the target into Draining.
    Preempt,
    /// Keep serving traffic until the newer candidate is ready and cuts over atomically.
    KeepActiveUntilCutover,
    /// Target is already in the requested active or terminal state (200 OK).
    Idempotent200,
    /// Target is already converging toward removal (202 Accepted).
    Idempotent202,
    /// Event does not affect this target; independent retirement proceeds.
    NoOp,
    /// Terminal tombstones never revive; allocate a new generation with a higher release sequence.
    CreateNewGeneration,
    /// Request conflicts with the pool state or lane invariants (409 Conflict).
    Conflict409,
    /// Pool is removing or permanently retired (410 Gone).
    Gone410,
}

/// Classify a pool operation against the unified five-state concurrency and preemption matrix.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures pool_admission(state, request, r)))]
pub fn decide_admission(
    state: WarmPoolAdmissionState,
    request: WarmPoolAdmissionRequest,
) -> WarmPoolAdmissionDecision {
    use WarmPoolAdmissionDecision::*;
    use WarmPoolAdmissionRequest::*;
    use WarmPoolStatus::*;

    match (state.status, request) {
        // Row 1: Preparing
        (Preparing, Claim) => {
            if matches!(state.mode, WarmPoolMode::LaneDefault)
                && state.is_sole_bootstrap_default
                && state.allow_cold_fallback_activation
            {
                PromoteToActiveAndAdmit
            } else {
                RejectNotReady
            }
        }
        (Preparing, PromoteCandidate) => {
            if state.candidate_ready_for_promotion {
                Admit
            } else {
                Conflict409
            }
        }
        (Preparing, Resize { target_replicas }) => resize_decision(state, target_replicas),
        (Preparing, NewCandidateArrived) => Preempt,
        (Preparing, RetireOrDelete) => Preempt,

        // Row 2: Active
        (Active, Claim) => Admit,
        (Active, PromoteCandidate) => Idempotent200,
        (Active, Resize { target_replicas }) => resize_decision(state, target_replicas),
        (Active, NewCandidateArrived) => KeepActiveUntilCutover,
        (Active, RetireOrDelete) => {
            if state.is_sole_active_lane_default {
                Conflict409
            } else {
                Admit
            }
        }

        // Row 3: Draining
        (Draining, Claim) => RerouteToCurrentActive,
        (Draining, PromoteCandidate) => Conflict409,
        (Draining, Resize { .. }) => Conflict409,
        (Draining, NewCandidateArrived) => NoOp,
        (Draining, RetireOrDelete) => Idempotent202,

        // Row 4: Removing
        (Removing, Claim) => Gone410,
        (Removing, PromoteCandidate) => Gone410,
        (Removing, Resize { .. }) => Gone410,
        (Removing, NewCandidateArrived) => NoOp,
        (Removing, RetireOrDelete) => Idempotent202,

        // Row 5: Retired (permanent irreversible tombstone)
        (Retired, Claim) => Gone410,
        (Retired, PromoteCandidate) => Gone410,
        (Retired, Resize { .. }) => Gone410,
        (Retired, NewCandidateArrived) => CreateNewGeneration,
        (Retired, RetireOrDelete) => Idempotent200,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures pool_resize(state, target_replicas, r)))]
fn resize_decision(
    state: WarmPoolAdmissionState,
    target_replicas: u32,
) -> WarmPoolAdmissionDecision {
    if target_replicas > MAX_TARGET_REPLICAS
        || (matches!(state.mode, WarmPoolMode::OnDemandCold) && target_replicas != 0)
        || state.violates_lane_minimum_replicas
    {
        WarmPoolAdmissionDecision::Conflict409
    } else {
        WarmPoolAdmissionDecision::Admit
    }
}

/// Invalid state transition errors for the warm pool five-state machine.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum WarmPoolTransitionError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("cannot transition warm pool out of terminal status `retired`")
    )]
    TerminalTombstoneImmutable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("invalid warm pool status transition from `{from}` to `{to}`")
    )]
    InvalidEdge {
        from: WarmPoolStatus,
        to: WarmPoolStatus,
    },
    #[cfg_attr(not(verus_keep_ghost), error(
        "cannot transition warm pool from `{from}` to `{to}` while {active_claims} claims remain in flight"
    ))]
    ActiveClaimsRemaining {
        from: WarmPoolStatus,
        to: WarmPoolStatus,
        active_claims: u64,
    },
}

/// Validate a directed edge in the five-state warm pool machine under Invariant I2.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures pool_transition(from, to, active_claims, r)))]
pub fn validate_status_transition(
    from: WarmPoolStatus,
    to: WarmPoolStatus,
    active_claims: u64,
) -> Result<(), WarmPoolTransitionError> {
    use WarmPoolStatus::*;

    if from.is_terminal() {
        return Err(WarmPoolTransitionError::TerminalTombstoneImmutable);
    }
    let legal_edge = matches!(
        (from, to),
        (Preparing, Active)
            | (Preparing, Draining)
            | (Active, Draining)
            | (Draining, Removing)
            | (Removing, Retired)
    );
    if !legal_edge {
        return Err(WarmPoolTransitionError::InvalidEdge { from, to });
    }
    if to.requires_zero_active_claims() && active_claims != 0 {
        return Err(WarmPoolTransitionError::ActiveClaimsRemaining {
            from,
            to,
            active_claims,
        });
    }
    Ok(())
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for WarmPoolTransitionError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for WarmPoolTransitionError {}
