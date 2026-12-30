verus! {

pub open spec fn admission_defaults(status: WarmPoolStatus, mode: WarmPoolMode, state: WarmPoolAdmissionState) -> bool {
    &&& state.status == status && state.mode == mode && state.active_claims == 0
    &&& !state.is_sole_bootstrap_default && !state.allow_cold_fallback_activation
    &&& !state.is_sole_active_lane_default && !state.candidate_ready_for_promotion
    &&& !state.violates_lane_minimum_replicas
}

pub open spec fn pool_resize(s: WarmPoolAdmissionState, asked: u32, r: WarmPoolAdmissionDecision) -> bool {
    if asked <= 1000 && (!(s.mode is OnDemandCold) || asked == 0) && !s.violates_lane_minimum_replicas {
        r is Admit
    } else {
        r is Conflict409
    }
}

// Group outcomes by the operation the caller is attempting. In particular,
// retiring cannot remove the only active default, even without outstanding claims.
pub open spec fn pool_admission(s: WarmPoolAdmissionState, q: WarmPoolAdmissionRequest, r: WarmPoolAdmissionDecision) -> bool {
    let phase = s.status;
    match q {
        WarmPoolAdmissionRequest::Claim => {
            &&& (r is Admit) == (phase is Active)
            &&& (r is Gone410) == (phase is Removing || phase is Retired)
            &&& (r is RerouteToCurrentActive) == (phase is Draining)
            &&& (r is PromoteToActiveAndAdmit) == (phase is Preparing && s.mode is LaneDefault
                && s.is_sole_bootstrap_default && s.allow_cold_fallback_activation)
            &&& (r is RejectNotReady) == (phase is Preparing
                && (!(s.mode is LaneDefault) || !s.is_sole_bootstrap_default || !s.allow_cold_fallback_activation))
        },
        WarmPoolAdmissionRequest::PromoteCandidate =>
            if phase is Active { r is Idempotent200 }
            else if phase is Preparing && s.candidate_ready_for_promotion { r is Admit }
            else if phase is Removing || phase is Retired { r is Gone410 }
            else { r is Conflict409 },
        WarmPoolAdmissionRequest::Resize { target_replicas } =>
            if phase is Active || phase is Preparing { pool_resize(s, target_replicas, r) }
            else if phase is Draining { r is Conflict409 }
            else { r is Gone410 },
        WarmPoolAdmissionRequest::NewCandidateArrived => {
            &&& (r is Preempt) == (phase is Preparing)
            &&& (r is KeepActiveUntilCutover) == (phase is Active)
            &&& (r is NoOp) == (phase is Draining || phase is Removing)
            &&& (r is CreateNewGeneration) == (phase is Retired)
        },
        WarmPoolAdmissionRequest::RetireOrDelete =>
            if phase is Preparing { r is Preempt }
            else if phase is Active && s.is_sole_active_lane_default { r is Conflict409 }
            else if phase is Active { r is Admit }
            else if phase is Retired { r is Idempotent200 }
            else { r is Idempotent202 },
    }
}

pub open spec fn pool_transition(from: WarmPoolStatus, to: WarmPoolStatus, count: u64,
    result: Result<(), WarmPoolTransitionError>) -> bool {
    let allowed = match to {
        WarmPoolStatus::Preparing => false,
        WarmPoolStatus::Active => from is Preparing,
        WarmPoolStatus::Draining => from is Preparing || from is Active,
        WarmPoolStatus::Removing => from is Draining,
        WarmPoolStatus::Retired => from is Removing,
    };
    result == if from is Retired { Err(WarmPoolTransitionError::TerminalTombstoneImmutable) }
    else if !allowed { Err(WarmPoolTransitionError::InvalidEdge {from, to}) }
    else if count > 0 && (to is Removing || to is Retired) {
        Err(WarmPoolTransitionError::ActiveClaimsRemaining {from, to, active_claims: count})
    } else { Ok(()) }
}

}
