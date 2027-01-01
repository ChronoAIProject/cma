use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_core_store::agent_commands::settlement_readback::rules::{
    matches_settlement, readback_plan, SettlementEvidence,
};
use mongodb::bson::Timestamp;

#[test]
fn command_readback_preserves_the_optional_operation_time() {
    let time = Timestamp {
        time: 123,
        increment: 5,
    };
    let plan = readback_plan("command-42", Some(time));
    assert_eq!((plan.id_field, plan.id), ("_id", "command-42"));
    assert!(plan.causal);
    assert_eq!(plan.operation_time, Some(time));
    assert_eq!(plan.seconds, 2);
    assert_eq!(
        readback_plan::<Timestamp>("command-42", None).operation_time,
        None
    );
}

#[test]
fn terminal_readback_preserves_both_identities_and_the_revision() {
    let receipt = ("owner", "command-42");
    let dispatch = Some((17_u64, 19_u64));
    let expected = SettlementEvidence {
        revision: 4,
        receipt: &receipt,
        dispatch: &dispatch,
    };
    let matches = |status, revision, receipt, dispatch| {
        matches_settlement(
            status,
            &SettlementEvidence {
                revision,
                receipt: &receipt,
                dispatch: &dispatch,
            },
            &expected,
            PartialEq::eq,
            PartialEq::eq,
        )
    };
    use AgentResponseStatus::*;
    assert!(matches(Completed, 4, receipt, dispatch));
    assert!(matches(Failed, 5, receipt, dispatch));
    assert!(matches(Cancelled, 6, receipt, dispatch));
    assert!(!matches(Queued, 4, receipt, dispatch));
    assert!(!matches(InProgress, 4, receipt, dispatch));
    assert!(!matches(WaitingAction, 4, receipt, dispatch));
    assert!(!matches(Completed, 3, receipt, dispatch));
    assert!(!matches(Completed, 4, ("peer", "command-42"), dispatch));
    assert!(!matches(Completed, 4, receipt, Some((17, 20))));
    assert!(!matches(Completed, 4, receipt, None));
}
