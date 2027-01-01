verus! {

pub open spec fn recovery_checkpoint_source_rule(status_change: Option<AgentStatus>, required: bool) -> bool {
    required == (status_change == Some(AgentStatus::Failed))
}

pub open spec fn recovery_checkpoint_turn_rule(turn: u64, first_append: u64, valid: bool) -> bool {
    valid == (0 < turn && turn < first_append)
}

}
