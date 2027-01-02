verus! {

pub open spec fn appended_checkpoint_rule(event: AppendedEvent, carries: bool) -> bool {
    carries == !(event is AgentMessage || event is AgentMessageDelta)
}

pub open spec fn appended_suggestion_rule(event: AppendedEvent, enqueues: bool) -> bool {
    enqueues == (event is TurnCompleted)
}

}
