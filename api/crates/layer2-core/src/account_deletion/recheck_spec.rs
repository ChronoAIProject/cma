verus! {

pub open spec fn blocked_recheck_rule(
    reason: Option<&ErasureBlock>,
    owner: Option<&str>,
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
    let retired_by_owner = match (reason, owner, retirement) {
        (
            Some(ErasureBlock::SandboxRetirementFailed { sandbox_id }),
            Some(account),
            RetirementObservation::Read { sandbox_id: observed_sandbox, owner: observed_owner, retired },
        ) => retired && observed_sandbox@ == sandbox_id@ && observed_owner@ == account@,
        _ => false,
    };
    let may_rearm = due && (time_clears || retired_by_owner);
    let should_observe = due && waiting_for_retirement && owner is Some && retirement is Unread;
    let should_defer = due && waiting_for_retirement && !retired_by_owner && !should_observe;
    let exact_observation = match action {
        BlockedRecheck::ObserveRetirement { sandbox_id: requested_sandbox, owner: requested_owner } => {
            match (reason, owner) {
                (Some(ErasureBlock::SandboxRetirementFailed { sandbox_id }), Some(account)) =>
                    requested_sandbox@ == sandbox_id@ && requested_owner@ == account@,
                _ => false,
            }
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

verus! {

pub open spec fn claim_effect_live_rule(expires: Option<u64>, observed: Option<u64>, live: bool) -> bool {
    live == (observed matches Some(now) && expires matches Some(deadline) && now < deadline)
}

}
