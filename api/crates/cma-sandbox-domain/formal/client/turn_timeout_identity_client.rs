use cma_sandbox_domain::turn_timeout::approval_checks::timeout_hex_rule;
use cma_sandbox_domain::turn_timeout::identity::*;
use vstd::prelude::*;

verus! {

pub fn check_binding(agent: AgentIncarnation<'_>, turn: TimeoutTurn<'_>, dispatch: TimeoutDispatch<'_>, prompt: &str) {
    let valid = timeout_binding_valid(agent, turn, dispatch, prompt);
    assert(valid ==> dispatch.prompt_id@ == prompt@ && turn.turn_sequence > 0 && turn.runtime_generation > 0 && dispatch.operation_sequence > 0 && timeout_hex_rule(dispatch.runtime_boot, 32, true)); // checks timeout_binding_rule with turn_timeout_identity_client::check_binding in turn_timeout::binding_and_active_turn_compare_every_field
}

pub fn check_turn(bound: AgentIncarnation<'_>, turn: TimeoutTurn<'_>, agent: AgentIncarnation<'_>, observed: ObservedTurn<'_>) {
    let same = same_incarnation(bound, agent);
    let itself = same_incarnation(bound, bound);
    assert(itself && (same ==> bound.creation_key@ == agent.creation_key@ && bound.agent_id@ == agent.agent_id@ && bound.creation_fingerprint@ == agent.creation_fingerprint@)); // checks same_incarnation_rule with turn_timeout_identity_client::check_turn in turn_timeout::binding_and_active_turn_compare_every_field
    let active = active_timeout_turn(bound, turn, agent, observed);
    assert(active ==> same && !observed.stop_requested && observed.active_turn == Some(turn.turn_sequence) && observed.runtime_generation == Some(turn.runtime_generation) && (observed.status is Working || observed.status is WaitingApproval)); // checks active_timeout_turn_rule with turn_timeout_identity_client::check_turn in turn_timeout::binding_and_active_turn_compare_every_field
}

}
