verus! {

pub open spec fn pool_step_label_rule(step: &PoolStep, label: &str) -> bool {
    &&& ((step is Steady) <==> label@ == "steady"@)
    &&& ((step is Converged) <==> label@ == "converged"@)
    &&& ((step is Busy) <==> label@ == "busy"@)
    &&& ((step is Superseded) <==> label@ == "superseded"@)
    &&& ((step is Failed) <==> label@ == "failed"@)
    &&& ((step is Activated) <==> label@ == "activated"@)
    &&& ((step is Draining) <==> label@ == "draining"@)
    &&& ((step is Removing) <==> label@ == "removing"@)
    &&& ((step is Retired) <==> label@ == "retired"@)
    &&& ((step is WaitingUntil) <==> label@ == "waiting_cooldown"@)
    &&& ((step is IdleUntil) <==> label@ == "idle_ttl"@)
    &&& ((step is WaitingForClaims) <==> label@ == "waiting_claims"@)
    &&& ((step is WaitingForProvider) <==> label@ == "waiting_provider"@)
    &&& ((step is WaitingForMutation) <==> label@ == "waiting_mutation"@)
    &&& ((step is Lost) <==> label@ == "lost"@)
}

pub open spec fn pool_step_retry_rule(step: &PoolStep, result: Option<i64>) -> bool {
    &&& (step matches PoolStep::WaitingUntil(at) ==> result == Some(*at))
    &&& (step matches PoolStep::IdleUntil(at) ==> result == Some(*at))
    &&& (!(step is WaitingUntil) && !(step is IdleUntil) ==> result is None)
}

pub open spec fn target_retry_rule<E>(
    step: &Result<PoolStep, E>, busy_until: Option<i64>, result: Option<i64>,
) -> bool {
    &&& (step matches Ok(PoolStep::Busy) ==> result == busy_until)
    &&& (step matches Ok(PoolStep::WaitingUntil(at)) ==> result == Some(*at))
    &&& (step matches Ok(PoolStep::IdleUntil(at)) ==> result == Some(*at))
    &&& (!(step matches Ok(PoolStep::Busy)) && !(step matches Ok(PoolStep::WaitingUntil(_)))
        && !(step matches Ok(PoolStep::IdleUntil(_))) ==> result is None)
}

pub open spec fn target_revisit_wait_rule(now_ms: i64, due_ms: i64, wait: u64) -> bool {
    let gap = due_ms as int - now_ms as int;
    &&& (gap <= 0 ==> wait == 0)
    &&& (0 < gap <= i64::MAX as int ==> wait as int == gap)
    &&& (gap > i64::MAX as int ==> wait == i64::MAX as u64)
}

}
