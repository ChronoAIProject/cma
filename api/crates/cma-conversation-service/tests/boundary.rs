use cma_conversation_service::readiness::{
    control_target_is_current, lineage_readiness, CommandTarget, LineageFacts, LineageReadiness,
};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[test]
fn command_target_refusal_priority() {
    let mut facts = LineageFacts {
        agent: AgentStatus::Paused,
        sandbox: SandboxStatus::Paused,
        stop_requested: true,
        command_order: 7,
        pre_restart_order: Some(7),
        active_turn: None,
        unsettled_first_message: false,
        command: CommandTarget::Message {
            startup_authority: false,
            interactive_followup: true,
        },
    };
    assert_eq!(lineage_readiness(facts), LineageReadiness::Unavailable);
    facts.stop_requested = false;
    assert_eq!(lineage_readiness(facts), LineageReadiness::Unavailable);
    facts.pre_restart_order = Some(6);
    assert_eq!(lineage_readiness(facts), LineageReadiness::NeedsPreparation);
    facts.sandbox = SandboxStatus::Reviving;
    assert_eq!(lineage_readiness(facts), LineageReadiness::Eligible);
    facts.sandbox = SandboxStatus::Retiring;
    assert_eq!(lineage_readiness(facts), LineageReadiness::Unavailable);
}

#[test]
fn control_requires_matching_turn() {
    assert!(control_target_is_current(Some(8), Some(8)));
    assert!(!control_target_is_current(Some(8), Some(9)));
    assert!(!control_target_is_current(Some(8), None));
    assert!(!control_target_is_current(None, Some(8)));
    assert!(!control_target_is_current(None, None));

    let mut facts = LineageFacts {
        agent: AgentStatus::Working,
        sandbox: SandboxStatus::Active,
        stop_requested: false,
        command_order: 7,
        pre_restart_order: None,
        active_turn: Some(8),
        unsettled_first_message: true,
        command: CommandTarget::Message {
            startup_authority: false,
            interactive_followup: true,
        },
    };
    assert_eq!(
        lineage_readiness(facts),
        LineageReadiness::WaitingForActiveTurn
    );
    facts.command = CommandTarget::Control {
        target_turn: Some(9),
    };
    assert_eq!(
        lineage_readiness(facts),
        LineageReadiness::TargetTurnChanged
    );
    facts.command = CommandTarget::Control {
        target_turn: Some(8),
    };
    assert_eq!(lineage_readiness(facts), LineageReadiness::Eligible);
}
