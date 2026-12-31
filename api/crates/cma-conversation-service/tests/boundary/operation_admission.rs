use cma_conversation_service::operation_admission::rules::*;
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;

#[test]
fn operation_admission_keeps_refusal_precedence() {
    let current = [AgentStatus::Working, AgentStatus::WaitingApproval];
    assert_eq!(
        active_turn(AgentStatus::Ready, &current, None),
        ActiveTurn::RefuseStatus
    );
    assert_eq!(
        active_turn(AgentStatus::Working, &current, Some(0)),
        ActiveTurn::NoTurn
    );
    assert_eq!(
        active_turn(AgentStatus::WaitingApproval, &current, Some(8)),
        ActiveTurn::Current(8)
    );
    let fenced = Some((7, AgentOperationDelivery::DispatchFenced));
    let recovering = Some((8, AgentOperationDelivery::RecoveryRequired));
    assert_eq!(operation_available(&[], None), DispatchGate::Available);
    assert_eq!(
        operation_available(&[], fenced),
        DispatchGate::InProgress(7)
    );
    assert_eq!(
        operation_available(&[], recovering),
        DispatchGate::RecoveryRequired(8)
    );
    let pending = [
        AgentSkillInstallStatus::Pending,
        AgentSkillInstallStatus::Installed,
    ];
    assert_eq!(
        operation_available(&pending, fenced),
        DispatchGate::SkillPending
    );
    assert_eq!(
        operation_available(&pending, recovering),
        DispatchGate::SkillPending
    );

    use FirstMessageBoundary::{Dispatch, Terminal};
    use FirstMessageDelivery::*;
    for (delivery, terminal, dispatch) in [
        (None, None, None),
        (Some(Queued), Some(Queued), Some(Queued)),
        (
            Some(DispatchFenced),
            Some(DispatchFenced),
            Some(DispatchFenced),
        ),
        (Some(WriteConfirmed), Some(WriteConfirmed), None),
        (Some(ExecutionObserved), Some(ExecutionObserved), None),
        (Some(Completed), None, None),
        (Some(Failed), None, None),
        (
            Some(RecoveryRequired),
            Some(RecoveryRequired),
            Some(RecoveryRequired),
        ),
    ] {
        assert_eq!(first_message_reservation(Terminal, delivery), terminal);
        assert_eq!(first_message_reservation(Dispatch, delivery), dispatch);
    }
}
