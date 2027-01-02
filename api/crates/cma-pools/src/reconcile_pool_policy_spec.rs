verus! {

pub open spec fn lane_references_pool(lane: &LaneRelease, pool_id: &str) -> bool {
    ||| lane.active_default_pool_id matches Some(active) && active@ == pool_id@
    ||| lane.candidate matches Some(candidate) && candidate.pool_id@ == pool_id@
}

pub open spec fn pool_scale_down_hold_rule(
    active_claims: u64, observed_replicas: Option<u32>, target_replicas: u32, result: bool,
) -> bool {
    result <==> (observed_replicas matches Some(running) && running >= 1)
        && active_claims >= 1 && target_replicas == 0
}

pub open spec fn pool_drain_plan_rule(
    status: WarmPoolStatus, active_claims: u64, observed_replicas: Option<u32>, pool_id: &str,
    lanes: &[LaneRelease],
    eligible_after_ms: Option<i64>, now_ms: i64, result: PoolDrainPlan,
) -> bool {
    let live = observed_replicas matches Some(replicas) && replicas > 0;
    let lane_reference = exists |i: int| 0 <= i < lanes@.len()
        && #[trigger] lane_references_pool(&lanes@[i], pool_id);
    let can_consider_removal = !live && active_claims == 0 && !lane_reference;
    let cooldown = eligible_after_ms matches Some(eligible_at) && eligible_at > now_ms;
    &&& (result is StopSpareCreation) <==> live && active_claims == 0
    &&& (result is WaitingUntil) <==> can_consider_removal && cooldown
    &&& (result matches PoolDrainPlan::WaitingUntil(at) ==> eligible_after_ms == Some(at))
    &&& (result is CheckRemoval) <==> can_consider_removal && !cooldown && status is Draining
    &&& (result is WaitingForClaims) <==> (
        active_claims > 0 || (!live && (lane_reference || !cooldown && !(status is Draining)))
    )
}

pub open spec fn pool_status_write_plan_rule(
    current: &WarmPoolTarget, revision: u64, expected_revision: u64,
    from: WarmPoolStatus, to: WarmPoolStatus, held_fence: Option<u64>, durable_fence: u64,
    result: Result<Option<PoolStatusWritePlan>, WarmPoolTransitionError>,
) -> bool {
    if revision != expected_revision || current.status != from {
        result == Ok(None)
    } else {
        match result {
            Err(error) => crate::warm_pool::pool_transition(from, to, current.active_claims, Err(error)),
            Ok(None) => false,
            Ok(Some(plan)) => {
                &&& crate::warm_pool::pool_transition(from, to, current.active_claims, Ok(()))
                &&& plan.require_no_claims == (to is Removing || to is Retired)
                &&& plan.clear_replicas == (!(to is Preparing) && !(to is Active))
                &&& plan.require_no_permit == (to is Removing || to is Retired)
                &&& plan.write == match held_fence {
                    None => PoolStatusWrite::Unfenced {
                        fence_lane_activation: current.mode is LaneDefault && to is Active,
                    },
                    Some(held) => if to is Retired {
                        PoolStatusWrite::Retire {
                            held_fence: held,
                            durable_fence: if held < durable_fence { durable_fence } else { held },
                        }
                    } else {
                        PoolStatusWrite::Fenced(held)
                    },
                }
            },
        }
    }
}

pub open spec fn candidate_withdrawal_rule(
    lane: Option<&LaneRelease>, expected_seq: Option<u64>, expected_fence: Option<u64>,
    pool_id: &str, require_expired: bool, now_ms: i64, result: CandidateWithdrawal,
) -> bool {
    result == if pool_id@.len() == 0 {
        CandidateWithdrawal::InvalidId
    } else if let Some(current) = lane {
        let sequence_mismatch = expected_seq matches Some(seq) && seq != current.release_seq;
        let matching_candidate = current.candidate matches Some(candidate)
            && candidate.pool_id@ == pool_id@
            && (!require_expired || now_ms >= candidate.deadline_at_ms);
        if !sequence_mismatch && matching_candidate {
            match expected_fence {
                Some(fence) => CandidateWithdrawal::Fenced(fence),
                None => CandidateWithdrawal::AtReleaseSequence(current.release_seq),
            }
        } else {
            CandidateWithdrawal::Refuse
        }
    } else {
        CandidateWithdrawal::ReadLane
    }
}

pub open spec fn withdrawn_candidate_drain_rule(
    status: WarmPoolStatus, held_fence: Option<u64>, durable_fence: u64,
    result: Option<(WarmPoolStatus, u64)>,
) -> bool {
    let can_drain = status is Preparing || status is Active;
    let held = match held_fence {
        Some(fence) => fence,
        None => 0,
    };
    &&& (result is Some) == can_drain
    &&& (result matches Some((prior, stored)) ==>
        prior == status && stored >= durable_fence && stored >= held
        && (stored == held || stored == durable_fence))
}

pub open spec fn pool_serve_plan_rule(
    target: &WarmPoolTarget, bound: bool, reconcile_requested: bool,
    replicas: Option<u32>, now_ms: i64, result: PoolServePlan,
) -> bool {
    let idle = crate::warm_pool::idle_deadline(target);
    let idle_expired = idle matches Some(at) && at <= now_ms;
    let settled = bound && !reconcile_requested && target.op_lease is None
        && replicas == Some(target.target_replicas);
    let hold_at_zero = target.target_replicas == 0 && target.active_claims > 0
        && (replicas matches Some(running) && running > 0);
    result == if idle_expired {
        PoolServePlan::ExpiredIdle(now_ms)
    } else if settled {
        match idle {
            Some(at) => PoolServePlan::IdleUntil(at),
            None => PoolServePlan::Steady,
        }
    } else if hold_at_zero {
        PoolServePlan::WaitingForClaims
    } else {
        PoolServePlan::Resize
    }
}

pub open spec fn pool_reconcile_stage_rule(
    mode: WarmPoolMode, status: WarmPoolStatus, result: PoolReconcileStage,
) -> bool {
    &&& (result is DrainLegacy) == (mode is OperatorCustom && (status is Preparing || status is Active))
    &&& (result is Prepare) == (!(mode is OperatorCustom) && status is Preparing)
    &&& (result is Serve) == (!(mode is OperatorCustom) && status is Active)
    &&& (result is Drain) == (status is Draining)
    &&& (result is Remove) == (status is Removing)
    &&& (result is Steady) == (status is Retired)
}

pub open spec fn drain_claim_diagnostic_rule(
    status: WarmPoolStatus, active_claims: u64, first_wait_ms: Option<i64>,
    retire_eligible_after_ms: Option<i64>, now_ms: i64, result: DrainClaimDiagnosticPlan,
) -> bool {
    let candidate = status is Draining && active_claims > 0;
    let ready = first_wait_ms matches Some(first) && (
        now_ms as int - first as int > 120_000
        || (retire_eligible_after_ms matches Some(durable)
            && now_ms as int - durable as int > 120_000)
    );
    &&& (result is ObserveWait) == (candidate && first_wait_ms is None)
    &&& (result is ReadOnce) == (candidate && ready)
    &&& (result is Skip) == (!candidate || (first_wait_ms is Some && !ready))
}

}
