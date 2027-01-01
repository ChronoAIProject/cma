verus! {

pub open spec fn blocked_recheck_rule(
    reason: Option<&ErasureBlock>,
    blocked: bool,
    unleased: bool,
    blocked_at: Option<u64>,
    ready_at: Option<u64>,
    now: u64,
    retirement: RetirementObservation,
    action: BlockedRecheck,
) -> bool {
    let due = blocked && unleased
        && (blocked_at matches Some(at) && now as int >= at as int + 900)
        && (ready_at matches Some(at) && now >= at);
    let time_clears = match reason {
        Some(ErasureBlock::BillingSettlementPending) => true,
        Some(ErasureBlock::HomeNotFinal { .. }) => true,
        Some(ErasureBlock::RetirementArchiveHold { .. }) => true,
        Some(ErasureBlock::ObjectStoreRefused { reason }) =>
            *reason == ErasureFailureCode::Unavailable || *reason == ErasureFailureCode::RateLimited,
        _ => false,
    };
    let waiting_for_retirement = reason matches Some(ErasureBlock::SandboxRetirementFailed { .. });
    let may_rearm = due && (time_clears || (waiting_for_retirement && retirement is Retired));
    let should_observe = due && waiting_for_retirement && retirement is Unread;
    let should_defer = due && waiting_for_retirement && retirement is StillBlocked;
    let exact_observation = match action {
        BlockedRecheck::ObserveRetirement(id) => match reason {
            Some(ErasureBlock::SandboxRetirementFailed { sandbox_id }) => id@ == sandbox_id@,
            _ => false,
        },
        _ => true,
    };
    &&& (action is Rearm) == may_rearm
    &&& (action is ObserveRetirement) == should_observe
    &&& (action is Defer) == should_defer
    &&& (action is KeepBlocked) == !(may_rearm || should_observe || should_defer)
    &&& exact_observation
}

}
