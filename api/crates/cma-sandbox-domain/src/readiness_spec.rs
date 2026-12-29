verus! {

pub open spec fn current_control_target(target: Option<u64>, current: Option<u64>) -> bool {
    match target {
        Some(turn) => current == Some(turn),
        None => false,
    }
}

pub open spec fn retained_lineage(facts: &LineageFacts) -> bool {
    &&& crate::status::agent_live(facts.agent, true)
    &&& !facts.stop_requested
    &&& !(facts.sandbox is Failed || facts.sandbox is Retiring || facts.sandbox is Retired)
    &&& (facts.pre_restart_order is Some ==> facts.pre_restart_order->Some_0 < facts.command_order)
}

pub open spec fn paused_message(facts: &LineageFacts) -> bool {
    facts.agent is Paused && facts.sandbox is Paused && match facts.command {
        CommandTarget::Message { startup_authority, .. } => !startup_authority,
        _ => false,
    }
}

pub open spec fn ordered_followup(facts: &LineageFacts) -> bool {
    let open_first = facts.unsettled_first_message
        && (facts.agent is Ready || facts.agent is Working || facts.agent is WaitingApproval);
    let open_turn = facts.agent is Working && facts.active_turn is Some;
    facts.sandbox is Active && (open_first || open_turn) && match facts.command {
        CommandTarget::Message { interactive_followup, .. } => interactive_followup,
        _ => false,
    }
}

pub open spec fn lineage_readiness_rule(facts: &LineageFacts, result: LineageReadiness) -> bool {
    let retained = retained_lineage(facts);
    let prepare = paused_message(facts);
    let wait = ordered_followup(facts);
    let current = match facts.command {
        CommandTarget::Message { .. } => true,
        CommandTarget::Control { target_turn } => current_control_target(target_turn, facts.active_turn),
    };
    &&& (result is Unavailable) == !retained
    &&& (result is NeedsPreparation) == (retained && prepare)
    &&& (result is WaitingForActiveTurn) == (retained && wait)
    &&& (result is TargetTurnChanged) == (retained && !current)
    &&& (result is Eligible) == (retained && !prepare && !wait && current)
}

pub open spec fn equal_readback_target(current: Option<u64>, expected: Option<u64>) -> bool {
    current == expected
}

pub open spec fn matching_command_readback(
    expected: &ReadbackIdentity,
    current: &ReadbackIdentity,
    state: ReadbackState,
    result: bool,
) -> bool {
    let same_target = (current.key@, current.target_turn) == (expected.key@, expected.target_turn);
    let same_work = state.same_receipt && state.same_claim;
    let runnable = state.valid && !(state.dispatched || state.terminal);
    result == (runnable && same_work && same_target)
}

pub open spec fn preparation_route_rule(
    channel: bool,
    first: bool,
    message: bool,
    startup: bool,
    result: PreparationRoute,
) -> bool {
    let eligible = !channel && message && !first;
    &&& (result is RefuseChannel) == channel
    &&& (result is NoPreparation) == (!channel && !eligible)
    &&& (result is RecheckStartup) == (eligible && startup)
    &&& (result is AuthorizeRevival) == (eligible && !startup)
}

pub open spec fn settlement_readback_rule(
    expected: &ReadbackIdentity,
    current: &ReadbackIdentity,
    same_receipt: bool,
    terminal: bool,
    bound: bool,
    result: SettlementReadback,
) -> bool {
    let identity_matches = same_receipt
        && (current.key@, current.target_turn) == (expected.key@, expected.target_turn);
    &&& (result is Corrupt) == !identity_matches
    &&& (result is Terminal) == (identity_matches && terminal)
    &&& result is ReconcileBound ==> bound
    &&& result is SettleUnbound ==> !bound
}

} // verus!
