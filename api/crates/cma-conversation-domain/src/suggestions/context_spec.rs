verus! {

pub open spec fn suggestion_turn_bounds_rule(
    same_owner: bool, count: usize, first_sequence: u64, first: AgentLogEvent<'_>, last: AgentLogEvent<'_>, turn: Option<u64>,
) -> bool {
    let whole = first == (AgentLogEvent::TurnStarted { turn_sequence: first_sequence })
        && last == (AgentLogEvent::TurnCompleted { turn_sequence: first_sequence });
    &&& turn is Some <==> same_owner && count < 129 && whole
    &&& turn is Some ==> turn->0 == first_sequence
}

pub open spec fn suggestion_turn_row_rule(
    turn_sequence: u64, offset: usize, same_agent: bool, sequence: u64, event: AgentLogEvent<'_>, row: SuggestionRow,
) -> bool {
    let next = same_agent && sequence == turn_sequence + offset;
    &&& row is Owner <==> next && event is OwnerMessage
    &&& row is Agent <==> next && event is AgentMessage
    &&& row is Refused <==> !next || event is ConversationGap || event is TurnFailed || (event is TurnStarted && offset > 0)
}

pub open spec fn suggestion_answer_admitted_rule(
    goal_blank: bool, goal_bytes: usize, from_agent: bool, answer_blank: bool, answer_bytes: usize, admitted: bool,
) -> bool {
    !admitted <==> goal_blank || goal_bytes > 4096 || !from_agent || answer_blank || answer_bytes > 8192
}

pub open spec fn suggestion_tail_row_rule(
    completed_sequence: u64, offset: usize, same_agent: bool, sequence: u64, event: AgentLogEvent<'_>, opens_conversation: bool, quiet: bool,
) -> bool {
    let restarts = event is TurnStarted || event is OwnerMessage || event is ConversationGap || opens_conversation;
    quiet <==> same_agent && !restarts && sequence == completed_sequence + offset + 1
}

/// The Agent has no work of its own beyond the answered turn.
pub open spec fn agent_idle(turn_sequence: u64, completed_sequence: u64, agent: AgentStanding) -> bool {
    &&& agent.ready && agent.queue_delivered && !agent.turn_active
    &&& agent.operation matches Some(operation) ==> operation.observed && operation.same_generation
        && operation.turn_sequence == turn_sequence && operation.sequence < completed_sequence
}

pub open spec fn suggestion_work_current_rule(
    turn_sequence: u64, completed_sequence: u64, agent: AgentStanding, work: SuggestionCurrency, current: bool,
) -> bool {
    current <==> {
        &&& work.same_agent && work.same_owner && work.same_authority && !work.newer_admission
        &&& agent.in_sandbox && agent.sandbox_accepts_work && agent_idle(turn_sequence, completed_sequence, agent)
        &&& work.quiet && work.later_rows < 129 && agent.last_sequence == completed_sequence + work.later_rows
    }
}

}
