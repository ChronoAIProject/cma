verus! {

pub open spec fn credit_pause_action_rule(action: &CreditStopAction, allowed: bool) -> bool {
    allowed <==> (action is Pause)
}

pub open spec fn credit_pause_incarnation_rule(
    target: CreditPauseCoordinates<'_>, observed: CreditPauseSnapshot<'_>, accepted: bool,
) -> bool {
    accepted <==> ((observed.payer@, observed.sandbox@, observed.created_at@, observed.generation_high_water)
        == (target.payer@, target.sandbox@, target.created_at@, target.generation)
        && observed.retired_at.is_none())
}

pub open spec fn credit_pause_retained_replay_rule(
    status: SandboxStatus, cause: Option<&str>,
    operation: Option<(MajorOpKind, &str)>, expected: &str, replay: bool,
) -> bool {
    replay <==> ((status is Pausing || status is Paused)
        && (cause matches Some(value) && value@ == "credit_stop"@)
        && (operation matches Some((kind, id)) && kind is PauseSandbox && id@ == expected@))
}

pub open spec fn credit_pause_fresh_route_rule(
    personal: Option<bool>, eligible: bool, route: CreditPauseFreshRoute,
) -> bool {
    let owner = match personal { Some(value) => value, None => true };
    &&& ((route is TargetChanged) <==> !owner)
    &&& ((route is PendingDrain) <==> (owner && !eligible))
    &&& ((route is Stage) <==> (owner && eligible))
}

pub open spec fn credit_pause_owner_epoch_rule(
    stored: u64, has_lease: bool, epoch: Option<u64>,
) -> bool {
    &&& (epoch.is_none() <==> (stored == 0 && has_lease))
    &&& (stored > 0 ==> epoch == Some(stored))
    &&& (stored == 0 && !has_lease ==> epoch == Some(1))
}

}
