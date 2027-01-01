verus! {

pub open spec fn recovery_checkpoint_source_rule(status_change: Option<AgentStatus>, required: bool) -> bool {
    required == (status_change == Some(AgentStatus::Failed))
}

pub open spec fn recovery_checkpoint_turn_rule(turn: u64, first_append: u64, valid: bool) -> bool {
    valid == (0 < turn && turn < first_append)
}

#[verifier::prophetic]
pub open spec fn recovery_checkpoint_proved_rule<F: FnOnce() -> bool>(recorded: bool, matches_agent: F, turn: u64, first_append: u64, proved: bool) -> bool {
    if recorded && recovery_checkpoint_turn_rule(turn, first_append, true) {
        matches_agent.ensures((), proved)
    } else {
        !proved
    }
}

// The comparison with the Agent has one answer.
#[verifier::prophetic]
pub open spec fn single_agent_answer<F: FnOnce() -> bool>(matches_agent: F) -> bool {
    !(matches_agent.ensures((), true) && matches_agent.ensures((), false))
}

}
