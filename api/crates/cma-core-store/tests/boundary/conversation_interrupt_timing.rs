use cma_core_store::conversation_interrupt_timing::{classify_write_admission, rules::*};
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{agent_io::CommandClaim, AgentLogKind, AgentOperationDelivery, AgentOperationKind},
    AgentId,
};

#[test]
fn only_a_claimed_first_interrupt_fence_selects_interrupt_admission() {
    let claim = CommandClaim {
        agent_id: AgentId("admission-agent".into()),
        command_id: AgentCommandId::generate(),
        holder: "fixture-holder".into(),
        fence: 1,
    };
    let fence = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 8,
        operation: AgentOperationKind::Interrupt,
        state: AgentOperationDelivery::DispatchFenced,
    };
    let other = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 8,
        operation: AgentOperationKind::UpdateSettings,
        state: AgentOperationDelivery::DispatchFenced,
    };
    assert_eq!(
        classify_write_admission(Some(&claim), Some(&fence)).0,
        "agent_interrupt"
    );
    assert_eq!(
        classify_write_admission(None, Some(&fence)).0,
        "agent_conversation"
    );
    assert_eq!(
        classify_write_admission(Some(&claim), None).0,
        "agent_conversation"
    );
    assert_eq!(
        classify_write_admission(Some(&claim), Some(&other)).0,
        "agent_conversation"
    );
}

#[test]
fn only_backoff_to_member_admission_counts_an_attempt() {
    assert!(retry_attempt(Stage::Backoff, Stage::MemberAdmission));
    assert!(!retry_attempt(Stage::Adoption, Stage::MemberAdmission));
    assert!(!retry_attempt(Stage::Backoff, Stage::Transaction));
}

#[test]
fn only_write_conflict_counts_as_contention() {
    assert!(write_conflict(Some(112)));
    assert!(!write_conflict(Some(50)));
    assert!(!write_conflict(None));
}

#[test]
fn fast_success_is_silent_and_failures_are_recorded() {
    assert_eq!(record(true, 99), Record::Skip);
    assert_eq!(record(true, 100), Record::Committed);
    assert_eq!(record(false, 0), Record::Uncommitted);
    assert_eq!(record(false, 100), Record::Uncommitted);
}
