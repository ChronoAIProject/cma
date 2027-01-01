verus! {

pub open spec fn stopped_turn_rule(
    status: AgentStatus, requested: Option<&AgentStopReason>, lease: Option<MajorOpKind>, active: Option<u64>, ended: Option<u64>,
) -> bool {
    let settles = status is Stopping && requested is Some && *requested->0 is Owner && lease is Some && lease->0 is StopAgent;
    ended == if settles { active } else { None }
}

pub open spec fn interrupted_message_rule(state: FirstMessageDelivery, turn: Option<u64>, ended: Option<u64>, settles: bool) -> bool {
    settles <==> ended is Some && turn == ended && !(state is Completed) && !(state is Failed)
}

} // verus!
