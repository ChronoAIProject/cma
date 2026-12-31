verus! {

pub open spec fn timeout_binding_rule(
    agent: AgentIncarnation<'_>, turn: TimeoutTurn<'_>, dispatch: TimeoutDispatch<'_>,
    expected_prompt: &str, valid: bool,
) -> bool {
    valid == {
        &&& super::approval_checks::timeout_identifier_rule(agent.agent_id, 256, true)
        &&& super::approval_checks::timeout_identifier_rule(agent.creation_key, 256, true)
        &&& super::approval_checks::timeout_hex_rule(agent.creation_fingerprint, 64, true)
        &&& super::approval_checks::timeout_identifier_rule(dispatch.command_id, 256, true)
        &&& super::approval_checks::timeout_hex_rule(dispatch.runtime_boot, 32, true)
        &&& super::approval_checks::timeout_identifier_rule(turn.conversation_id, 1024, true)
        &&& turn.turn_sequence > 0 && turn.runtime_generation > 0 && dispatch.operation_sequence > 0
        &&& dispatch.prompt_id@ == expected_prompt@
    }
}

pub open spec fn same_incarnation_rule(
    left: AgentIncarnation<'_>, right: AgentIncarnation<'_>, same: bool,
) -> bool {
    same == (left.agent_id@ == right.agent_id@ && left.creation_key@ == right.creation_key@
        && left.creation_fingerprint@ == right.creation_fingerprint@)
}

pub open spec fn active_timeout_turn_rule(
    bound: AgentIncarnation<'_>, turn: TimeoutTurn<'_>, agent: AgentIncarnation<'_>,
    observed: ObservedTurn<'_>, active: bool,
) -> bool {
    active == {
        &&& same_incarnation_rule(bound, agent, true)
        &&& observed.active_turn == Some(turn.turn_sequence)
        &&& observed.runtime_generation == Some(turn.runtime_generation)
        &&& observed.conversation_id is Some && observed.conversation_id->0@ == turn.conversation_id@
        &&& observed.status is Working || observed.status is WaitingApproval
        &&& !observed.stop_requested
    }
}

}
