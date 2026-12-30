use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::revive_interruption_rules::*;

#[test]
fn only_the_exact_successor_control_can_interrupt_a_wake() {
    for kind in [MajorOpKind::StopAgent, MajorOpKind::DeleteAgent] {
        let mut control =
            ActiveOpLease::successor(None, "control".into(), kind, "member".into(), 1_000).unwrap();
        assert_eq!(
            revive_interruption_control(0, Some(&control)),
            Some(&control)
        );
        assert!(revive_interruption_control(control.op_fence, Some(&control)).is_none());
        control.phase = OpExecPhase::FencingRollback;
        assert!(revive_interruption_control(0, Some(&control)).is_none());
    }
    let startup = ActiveOpLease::successor(
        None,
        "start".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        1_000,
    )
    .unwrap();
    assert!(revive_interruption_control(0, Some(&startup)).is_none());
    assert!(revive_interruption_control(0, None).is_none());
}

#[test]
fn only_covered_unexecuted_commands_advance_their_revision() {
    let queued = WakeInterruptionCommand {
        status: AgentResponseStatus::Queued,
        revision: 7,
        cursor: 19,
        lease: false,
        dispatch: false,
        failure: false,
        observation: false,
    };
    assert_eq!(
        revive_interruption_plan(queued, 19),
        WakeInterruption::Cancel { revision: 8 }
    );
    assert_eq!(
        revive_interruption_plan(queued, 18),
        WakeInterruption::Refuse
    );
    assert_eq!(
        revive_interruption_plan(
            WakeInterruptionCommand {
                status: AgentResponseStatus::Cancelled,
                ..queued
            },
            19
        ),
        WakeInterruption::PreserveCancellation
    );
    assert_eq!(
        revive_interruption_plan(
            WakeInterruptionCommand {
                dispatch: true,
                ..queued
            },
            19
        ),
        WakeInterruption::Refuse
    );
    assert_eq!(
        revive_interruption_plan(
            WakeInterruptionCommand {
                revision: u64::MAX,
                ..queued
            },
            19
        ),
        WakeInterruption::RevisionOverflow
    );
}

#[test]
fn only_the_controlled_agents_exact_receipt_key_is_staged() {
    let receipt = WakeInterruptionReceipt {
        map_key: "wake",
        command: "wake",
        agent: "agent",
    };
    let wrong = WakeInterruptionReceipt {
        map_key: "other-command",
        ..receipt
    };
    assert_eq!(
        revive_interruption_receipt("agent", receipt),
        WakeReceiptSelection::Stage
    );
    assert_eq!(
        revive_interruption_receipt("agent", wrong),
        WakeReceiptSelection::ConflictingKey
    );
    assert_eq!(
        revive_interruption_receipt("another-agent", receipt),
        WakeReceiptSelection::Ignore
    );
    assert_eq!(
        revive_interruption_receipt("another-agent", wrong),
        WakeReceiptSelection::Ignore
    );
}

#[test]
fn every_parked_candidate_is_selected_or_the_first_bad_key_is_returned() {
    let exact = WakeInterruptionReceipt {
        map_key: "key",
        command: "key",
        agent: "agent",
    };
    let foreign = WakeInterruptionReceipt {
        map_key: "wrong",
        command: "key",
        agent: "other-agent",
    };
    let bad = WakeInterruptionReceipt {
        map_key: "wrong",
        ..exact
    };
    assert_eq!(revive_interruption_set("agent", &[]), Ok(vec![]));
    assert_eq!(
        revive_interruption_set("agent", &[foreign, exact, exact]),
        Ok(vec![false, true, true])
    );
    assert_eq!(
        revive_interruption_set("agent", &[foreign, exact, bad, exact]),
        Err(2)
    );
    assert_eq!(
        revive_interruption_set("agent", &[bad, foreign, bad]),
        Err(0)
    );
}
