use cma_conversation_service::operation_admission::rules::*;
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use vstd::prelude::*;

verus! {

pub fn check_active_turn(status: AgentStatus, allowed: &[AgentStatus], sequence: Option<u64>) {
    let denied = active_turn(AgentStatus::Ready, &[AgentStatus::Working], Some(8));
    assert(denied is RefuseStatus); // checks active_turn_rule with operation_admission_client::check_active_turn in operation_admission::operation_admission_keeps_refusal_precedence
    let present = active_turn(AgentStatus::Working, &[AgentStatus::Working], Some(8));
    assert(present == ActiveTurn::Current(8));
    let zero = active_turn(AgentStatus::Working, &[AgentStatus::Working], Some(0));
    assert(zero is NoTurn);
    let result = active_turn(status, allowed, sequence);
    assert(result is RefuseStatus ==> forall|i: int| 0 <= i < allowed@.len() ==> #[trigger] allowed@[i] != status);
}

pub fn check_first_message_reservation(boundary: FirstMessageBoundary, delivery: Option<FirstMessageDelivery>) {
    let confirmed = Some(FirstMessageDelivery::WriteConfirmed);
    let dispatch = first_message_reservation(FirstMessageBoundary::Dispatch, confirmed);
    assert(dispatch is None); // checks first_message_reservation_rule with operation_admission_client::check_first_message_reservation in operation_admission::operation_admission_keeps_refusal_precedence
    let terminal = first_message_reservation(FirstMessageBoundary::Terminal, confirmed);
    assert(terminal == confirmed);
    let queued = Some(FirstMessageDelivery::Queued);
    let unsettled = first_message_reservation(FirstMessageBoundary::Dispatch, queued);
    assert(unsettled == queued);
    let result = first_message_reservation(boundary, delivery);
    assert(result is Some ==> result == delivery);
}

pub fn check_operation_available(skills: &[AgentSkillInstallStatus], operation: Option<(u64, AgentOperationDelivery)>) {
    let fenced = Some((7, AgentOperationDelivery::DispatchFenced));
    let pending = operation_available(&[AgentSkillInstallStatus::Pending], fenced);
    assert(pending is SkillPending); // checks operation_available_rule with operation_admission_client::check_operation_available in operation_admission::operation_admission_keeps_refusal_precedence
    let current = operation_available(&[AgentSkillInstallStatus::Installed], fenced);
    assert(current == DispatchGate::InProgress(7));
    let recovered = operation_available(&[], Some((8, AgentOperationDelivery::RecoveryRequired)));
    assert(recovered == DispatchGate::RecoveryRequired(8));
    let result = operation_available(skills, operation);
    if let DispatchGate::InProgress(sequence) = result {
        assert(operation == Some((sequence, AgentOperationDelivery::DispatchFenced)));
    }
}

}
