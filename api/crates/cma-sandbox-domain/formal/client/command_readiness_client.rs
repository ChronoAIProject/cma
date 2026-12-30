use cma_sandbox_domain::readiness::*;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

verus! {

pub fn unavailable_lineage_wins() {
    let facts = LineageFacts {
        agent: AgentStatus::Paused,
        sandbox: SandboxStatus::Paused,
        stop_requested: true,
        command_order: 7,
        pre_restart_order: None,
        active_turn: None,
        unsettled_first_message: false,
        command: CommandTarget::Message {
            startup_authority: false,
            interactive_followup: true,
        },
    };
    let decision = lineage_readiness(facts);
    assert(decision is Unavailable); // checks lineage_readiness_rule with unavailable_lineage_wins in command_readiness_cases::command_target_refusal_priority
}

pub fn control_requires_exact_active_turn() {
    let same = control_target_is_current(Some(8), Some(8));
    let other = control_target_is_current(Some(8), Some(9));
    let missing = control_target_is_current(None, None);
    assert(same && !other && !missing); // checks current_control_target with control_requires_exact_active_turn in command_readiness_cases::control_requires_matching_turn
}

pub fn mismatched_turn_prevents_dispatch() {
    let expected = ReadbackIdentity { key: "key", target_turn: Some(12) };
    let current = ReadbackIdentity { key: "key", target_turn: Some(13) };
    let state = ReadbackState { valid: true, same_receipt: true, same_claim: true, dispatched: false, terminal: false };
    let result = dispatchable_readback(expected, current, state);
    assert(!result); // checks matching_command_readback with mismatched_turn_prevents_dispatch in command_readiness_cases::readback_requires_the_exact_live_claim
}

pub fn exact_readback_target() {
    let absent = equal_target_turn(None, None);
    let changed = equal_target_turn(Some(2), Some(3));
    assert(absent && !changed); // checks equal_readback_target with exact_readback_target in command_readiness_cases::readback_requires_the_exact_live_claim
}

pub fn channel_refusal_precedes_startup_and_first_message() {
    let result = preparation_route(true, true, true, true);
    assert(result is RefuseChannel); // checks preparation_route_rule with channel_refusal_precedes_startup_and_first_message in command_readiness_cases::preparation_selects_the_exact_route
}

pub fn uncertain_reply_preserves_bound_command(
    expected: ReadbackIdentity,
    current: ReadbackIdentity,
    same_receipt: bool,
    terminal: bool,
    bound: bool,
) {
    let selected = settlement_readback(expected, current, same_receipt, terminal, bound);
    let replay = ReadbackIdentity { key: "retained", target_turn: Some(4) };
    let different = ReadbackIdentity { key: "retained", target_turn: Some(5) };
    let committed = settlement_readback(replay, replay, true, false, true);
    let wrong_target = settlement_readback(replay, different, true, true, true);
    assert((selected is SettleUnbound ==> !bound && !terminal && same_receipt) && committed is ReconcileBound && wrong_target is Corrupt); // checks settlement_readback_rule with uncertain_reply_preserves_bound_command in command_readiness_cases::settlement_reconciles_an_exact_bound_receipt
}

} // verus!
