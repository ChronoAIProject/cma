verus! {

pub open spec fn restart_effect_rule(update: RestartUpdate, effect: RestartEffect) -> bool {
    &&& effect is Refuse <==> update is LiveOutput
    &&& effect is Keep <==> update is Bookkeeping
}

pub open spec fn published_head_rule(appended: usize, turn_closed: bool, publishes: bool) -> bool {
    !publishes <==> appended == 0 && !turn_closed
}

pub open spec fn finished_prompt_rule(
    turn: u64, operation_turn: u64, stage: DeliveryStage, completes: bool, delivered: bool, finished: bool,
) -> bool {
    finished <==> stage is Observed && turn == operation_turn && delivered && completes
}

pub open spec fn prompt_origin_rule(same_agent: bool, row: u64, named: u64, turn: u64, same_time: bool, proves: bool) -> bool {
    !proves <==> !same_agent || !same_time || turn != row || turn != named
}

pub open spec fn retired_message_rule(
    message: u64, origin: u64, delivered: bool, same_payload: bool, same_dispatch: bool, retires: bool,
) -> bool {
    !retires <==> !delivered || !same_payload || !same_dispatch || origin != message
}

}
