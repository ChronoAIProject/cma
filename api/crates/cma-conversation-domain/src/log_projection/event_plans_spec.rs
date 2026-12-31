verus! {

pub open spec fn owner_projection_rule(
    active: Option<(u64, Option<u64>)>, steering: bool, queued: usize, limit: usize,
    sequence: u64, plan: OwnerProjection,
) -> bool {
    match plan {
        OwnerProjection::QueueFull => active is None && queued >= limit,
        OwnerProjection::Queue { sequence: source } =>
            active is None && queued < limit && source == sequence,
        OwnerProjection::Duplicate => active is Some && active->Some_0.1 is Some && !steering,
        OwnerProjection::Initial { turn, sequence: source } =>
            !steering && active == Some((turn, None)) && source == sequence,
        OwnerProjection::Steering { turn, sequence: source } =>
            steering && active is Some && active->Some_0.0 == turn && source == sequence,
    }
}

pub open spec fn agent_message_projection_rule(
    active: Option<(u64, Option<u64>, Option<u64>)>, sequence: u64, content: &str,
    plan: Option<AgentMessageProjection>,
) -> bool {
    let has_owner = active is Some && active->Some_0.1 is Some;
    &&& (plan is Some) == has_owner
    &&& plan is Some ==> {
        let (turn, _, first) = active->Some_0;
        let projected = plan->Some_0;
        &&& projected.turn == turn
        &&& projected.sequence == sequence
        &&& (first == Some(projected.first_assistant)
            || (first is None && projected.first_assistant == sequence))
        &&& projected.nonempty == (exists |index: int| 0 <= index < content@.len()
            && !(#[trigger] content@[index]).is_whitespace())
    }
}

pub open spec fn terminal_projection_rule(
    active: Option<(u64, Option<u64>, u64)>, event_turn: u64, sequence: u64,
    stamp: &str, kind: TerminalLogKind, plan: Option<TerminalProjection>,
) -> bool {
    let qualifying = active is Some && active->Some_0.0 == event_turn && active->Some_0.1 is Some;
    match plan {
        None => !qualifying,
        Some(plan) => qualifying && plan.end == sequence && plan.stamp@ == stamp@ && plan.source_completed == (kind is Completed)
            && match plan.outcome {
                TerminalProjectionOutcome::Completed => kind is Completed && active->Some_0.2 == 0,
                TerminalProjectionOutcome::Failed { class, detail } => match kind {
                    TerminalLogKind::Failed { class: named_class, detail: named_detail } =>
                        class@ == named_class@ && detail@ == named_detail@,
                    _ => false,
                },
                TerminalProjectionOutcome::Interrupted => kind is Interrupted,
                TerminalProjectionOutcome::IncompleteOutput { lost_frames } =>
                    kind is Completed && lost_frames == active->Some_0.2 && lost_frames > 0,
            },
    }
}

pub open spec fn turn_title_rule(
    previous: Option<u64>, turn: u64, first_message: Option<FirstMessageProjection>,
    queued_owner: Option<u64>, had_owner_input: bool, plan: TurnTitleProjection,
) -> bool {
    let setup = first_message is Some && !first_message->Some_0.is_task;
    let after_setup = !setup
        || (first_message->Some_0.turn_sequence is Some
            && first_message->Some_0.turn_sequence->Some_0 < turn);
    &&& (previous is Some ==> plan.title_turn == previous)
    &&& (previous is None ==> (
        (plan.title_turn == Some(turn)) == after_setup
        && (plan.title_turn is None) == !after_setup))
    &&& plan.eligible == (queued_owner is None && (setup || !had_owner_input))
}

}
