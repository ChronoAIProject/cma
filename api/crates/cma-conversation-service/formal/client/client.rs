use cma_conversation_service::readiness::*;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use vstd::prelude::*;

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
    assert(decision is Unavailable); // checks lineage_readiness_rule with unavailable_lineage_wins in command_target_refusal_priority
}

pub fn control_requires_exact_active_turn() {
    let same = control_target_is_current(Some(8), Some(8));
    let other = control_target_is_current(Some(8), Some(9));
    let missing = control_target_is_current(None, None);
    assert(same && !other && !missing); // checks current_control_target with control_requires_exact_active_turn in control_requires_matching_turn
}

} // verus!
