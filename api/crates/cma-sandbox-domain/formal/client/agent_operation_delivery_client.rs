use cma_sandbox_domain::agent_operation_delivery::{
    permits_operation_delivery, valid_operation_delivery, valid_retired_prompt_recovery,
    AgentOperationDelivery, OperationDeliveryAction, OperationDeliveryEvidence, RetiredPromptEvidence,
};
use vstd::prelude::*;

verus! {

pub fn check_operation_delivery_action(state: AgentOperationDelivery) {
    let first = permits_operation_delivery(state, OperationDeliveryAction::FailOrRequireRecovery);
    assert(first == (state is DispatchFenced)); // checks operation_delivery_action_rule with agent_operation_delivery_client::check_operation_delivery_action in agent_operation_delivery::operation_actions_preserve_dispatch_custody
    let recover = permits_operation_delivery(AgentOperationDelivery::RecoveryRequired, OperationDeliveryAction::ConfirmWrite);
    assert(recover);
    let finished = permits_operation_delivery(AgentOperationDelivery::ExecutionObserved, OperationDeliveryAction::HoldDispatch);
    assert(!finished);
}

pub fn check_operation_delivery_shape(evidence: OperationDeliveryEvidence) {
    let valid = valid_operation_delivery(AgentOperationDelivery::ExecutionObserved, evidence);
    assert(valid == (evidence.execution && !evidence.failed_at && !evidence.failure)); // checks operation_delivery_shape_rule with agent_operation_delivery_client::check_operation_delivery_shape in agent_operation_delivery::operation_record_validation_requires_its_exact_shape
    let confirmed = OperationDeliveryEvidence { write: true, execution: false, failed_at: false, failure: false };
    let valid = valid_operation_delivery(AgentOperationDelivery::WriteConfirmed, confirmed);
    assert(valid);
    let valid = valid_operation_delivery(AgentOperationDelivery::PreWriteFailed, confirmed);
    assert(!valid);
}

pub fn check_retired_prompt_recovery() {
    let allowed = valid_retired_prompt_recovery(RetiredPromptEvidence {
        state: AgentOperationDelivery::RecoveryRequired,
        is_send_message: true,
        write_confirmed: false,
        execution_observed: false,
        failure: Some(("input_write_ambiguous", "runtime unavailable: conversation link has retired")),
        recovered_at: Some(9),
        failed_at: Some(9),
    });
    assert(allowed); // checks retired_prompt_recovery_rule with agent_operation_delivery_client::check_retired_prompt_recovery in agent_operation_delivery::retired_prompt_recovery_requires_exact_evidence
    let refused = valid_retired_prompt_recovery(RetiredPromptEvidence {
        state: AgentOperationDelivery::RecoveryRequired,
        is_send_message: true,
        write_confirmed: false,
        execution_observed: false,
        failure: Some(("input_write_ambiguous", "runtime unavailable: conversation link has retired")),
        recovered_at: Some(8),
        failed_at: Some(9),
    });
    assert(!refused);
}

} // verus!
