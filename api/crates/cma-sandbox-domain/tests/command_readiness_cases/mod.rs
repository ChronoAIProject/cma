use cma_sandbox_domain::readiness::{
    control_target_is_current, dispatchable_readback, equal_target_turn, lineage_readiness,
    preparation_route, CommandTarget, LineageFacts, LineageReadiness, PreparationRoute,
    ReadbackIdentity, ReadbackState,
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

#[test]
fn readback_requires_the_exact_live_claim() {
    let expected = ReadbackIdentity {
        key: "key",
        target_turn: Some(12),
    };
    let exact = ReadbackIdentity {
        key: "key",
        target_turn: Some(12),
    };
    let foreign = ReadbackIdentity {
        key: "other",
        target_turn: Some(12),
    };
    let another_turn = ReadbackIdentity {
        key: "key",
        target_turn: Some(13),
    };
    let state = ReadbackState {
        valid: true,
        same_receipt: true,
        same_claim: true,
        dispatched: false,
        terminal: false,
    };
    assert!(dispatchable_readback(expected, exact, state));
    assert!(!dispatchable_readback(expected, foreign, state));
    assert!(!dispatchable_readback(expected, another_turn, state));
    assert!(!dispatchable_readback(
        expected,
        exact,
        ReadbackState {
            valid: false,
            ..state
        }
    ));
    assert!(!dispatchable_readback(
        expected,
        exact,
        ReadbackState {
            same_receipt: false,
            ..state
        }
    ));
    assert!(!dispatchable_readback(
        expected,
        exact,
        ReadbackState {
            same_claim: false,
            ..state
        }
    ));
    assert!(!dispatchable_readback(
        expected,
        exact,
        ReadbackState {
            dispatched: true,
            ..state
        }
    ));
    assert!(!dispatchable_readback(
        expected,
        exact,
        ReadbackState {
            terminal: true,
            ..state
        }
    ));
    assert!(equal_target_turn(None, None));
    assert!(!equal_target_turn(Some(12), None));
}

#[test]
fn preparation_selects_the_exact_route() {
    assert_eq!(
        preparation_route(true, true, true, true),
        PreparationRoute::RefuseChannel
    );
    assert_eq!(
        preparation_route(false, true, true, true),
        PreparationRoute::NoPreparation
    );
    assert_eq!(
        preparation_route(false, false, false, true),
        PreparationRoute::NoPreparation
    );
    assert_eq!(
        preparation_route(false, false, true, true),
        PreparationRoute::RecheckStartup
    );
    assert_eq!(
        preparation_route(false, false, true, false),
        PreparationRoute::AuthorizeRevival
    );
}

#[test]
fn settlement_reconciles_an_exact_bound_receipt() {
    use cma_sandbox_domain::readiness::{
        settlement_readback, ReadbackIdentity, SettlementReadback,
    };

    let expected = ReadbackIdentity {
        key: "retained",
        target_turn: Some(4),
    };
    let other_key = ReadbackIdentity {
        key: "other",
        ..expected
    };
    let other_turn = ReadbackIdentity {
        target_turn: Some(5),
        ..expected
    };
    assert_eq!(
        settlement_readback(expected, expected, true, false, true),
        SettlementReadback::ReconcileBound
    );
    assert_eq!(
        settlement_readback(expected, expected, true, true, true),
        SettlementReadback::Terminal
    );
    assert_eq!(
        settlement_readback(expected, expected, true, false, false),
        SettlementReadback::SettleUnbound
    );
    assert_eq!(
        settlement_readback(expected, expected, false, true, true),
        SettlementReadback::Corrupt
    );
    assert_eq!(
        settlement_readback(expected, other_key, true, false, true),
        SettlementReadback::Corrupt
    );
    assert_eq!(
        settlement_readback(expected, other_turn, true, false, true),
        SettlementReadback::Corrupt
    );
}
