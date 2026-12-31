verus! {

pub open spec fn turn_finished_type(event_type: Seq<char>) -> bool {
    ||| event_type == "turn_completed"@
    ||| event_type == "turn_failed"@
    ||| event_type == "turn_interrupted"@
}

pub open spec fn step_type(event_type: Seq<char>) -> bool {
    ||| event_type == "owner_message"@
    ||| event_type == "agent_message"@
    ||| event_type == "approval_requested"@
    ||| event_type == "approval_resolved"@
    ||| event_type == "tool_call_started"@
    ||| event_type == "tool_call_updated"@
    ||| event_type == "tool_output_reported"@
}

pub open spec fn turn_of(event: AgentLogEvent) -> Option<u64> {
    match event {
        AgentLogEvent::TurnStarted { turn_sequence } => Some(turn_sequence),
        AgentLogEvent::TurnCompleted { turn_sequence } => Some(turn_sequence),
        AgentLogEvent::TurnFailed { turn_sequence } => Some(turn_sequence),
        AgentLogEvent::TurnInterrupted { turn_sequence } => Some(turn_sequence),
        _ => None,
    }
}

pub open spec fn recorded_task_event_rule(
    event: AgentLogEvent, recorded: Option<(&'static str, Option<u64>)>,
) -> bool {
    &&& recorded is None <==> event is Stopped || event is Deleted || event is Other
    &&& recorded matches Some((name, turn)) ==> {
        &&& turn == turn_of(event)
        &&& event is TurnStarted ==> name@ == "turn_started"@
        &&& event is ConversationGap ==> name@ == "conversation_gap"@
        &&& turn is Some && !(event is TurnStarted) ==> turn_finished_type(name@)
        &&& turn is None && !(event is ConversationGap) ==> step_type(name@)
        &&& event is TurnCompleted ==> name@ == "turn_completed"@
        &&& event is TurnFailed ==> name@ == "turn_failed"@
        &&& event is TurnInterrupted ==> name@ == "turn_interrupted"@
        &&& event is OwnerMessage ==> name@ == "owner_message"@
        &&& event is AgentMessage ==> name@ == "agent_message"@
        &&& event is ApprovalRequested ==> name@ == "approval_requested"@
        &&& event is ApprovalResolved ==> name@ == "approval_resolved"@
        &&& event is ToolCallStarted ==> name@ == "tool_call_started"@
        &&& event is ToolCallUpdated ==> name@ == "tool_call_updated"@
        &&& event is ToolOutputReported ==> name@ == "tool_output_reported"@
    }
}

pub open spec fn task_activity_event_rule(event_type: &str, event: TaskActivityEvent) -> bool {
    match event {
        TaskActivityEvent::TurnStarted => event_type@ == "turn_started"@,
        TaskActivityEvent::TurnFinished => turn_finished_type(event_type@),
        TaskActivityEvent::Step => step_type(event_type@),
        TaskActivityEvent::Gap => event_type@ == "conversation_gap"@,
        TaskActivityEvent::Unlisted => event_type@ != "turn_started"@
            && event_type@ != "conversation_gap"@
            && !turn_finished_type(event_type@)
            && !step_type(event_type@),
    }
}

pub open spec fn is_task_activity_rule(event: TaskActivityEvent, activity: bool) -> bool {
    !activity <==> event is Gap || event is Unlisted
}

pub open spec fn task_evidence_valid_rule(
    same_agent: bool, sequence: u64, last_sequence: u64, readable_time: bool, valid: bool,
) -> bool {
    valid <==> same_agent && readable_time && 1 <= sequence <= last_sequence
}

pub open spec fn names_own_turn(facts: TaskActivityFacts) -> bool {
    facts.valid && facts.event is TurnStarted && facts.turn_sequence == Some(facts.sequence)
}

/// The first sequence of the evidence that dates this activity. Incomplete evidence has none.
pub open spec fn evidence_begins(latest: TaskActivityFacts, start: Option<TaskActivityFacts>) -> Option<u64> {
    match latest.event {
        TaskActivityEvent::Step => Some(latest.sequence),
        TaskActivityEvent::TurnStarted => if names_own_turn(latest) { Some(latest.sequence) } else { None },
        TaskActivityEvent::TurnFinished => if start is Some
            && names_own_turn(start->0)
            && latest.turn_sequence == Some(start->0.sequence)
            && start->0.sequence < latest.sequence { Some(start->0.sequence) } else { None },
        _ => None,
    }
}

pub open spec fn gap_precedes(gap: Option<TaskActivityFacts>, since: u64) -> bool {
    gap matches Some(gap) ==> gap.valid && gap.event is Gap && gap.sequence < since
}

pub open spec fn task_activity_counts_rule(
    latest: TaskActivityFacts, start: Option<TaskActivityFacts>, gap: Option<TaskActivityFacts>, counts: bool,
) -> bool {
    counts <==> latest.valid
        && (evidence_begins(latest, start) matches Some(since) && gap_precedes(gap, since))
}

}
