use cma_sandbox_domain::agent_operation_delivery::{
    permits_operation_delivery, valid_operation_delivery, valid_retired_prompt_recovery,
    AgentOperationDelivery, OperationDeliveryAction, OperationDeliveryEvidence, RetiredPromptEvidence,
};
use vstd::prelude::*;

verus! {

pub fn check_operation_delivery_action(state: AgentOperationDelivery) {
    let first = permits_operation_delivery(state, OperationDeliveryAction::FailOrRequireRecovery);
    assert(first == (state is DispatchFenced)); // checks operation_delivery_action_rule with agent_operation_delivery_client::check_operation_delivery_action in operation_delivery_boundary::dispatch_action_checks_retained_state
    let recover = permits_operation_delivery(AgentOperationDelivery::RecoveryRequired, OperationDeliveryAction::ConfirmWrite);
    assert(recover);
    let finished = permits_operation_delivery(AgentOperationDelivery::ExecutionObserved, OperationDeliveryAction::HoldDispatch);
    assert(!finished);
}

pub fn check_operation_delivery_shape(evidence: OperationDeliveryEvidence) {
    let valid = valid_operation_delivery(AgentOperationDelivery::ExecutionObserved, evidence);
    assert(valid == (evidence.execution && !evidence.failed_at && !evidence.failure)); // checks operation_delivery_shape_rule with agent_operation_delivery_client::check_operation_delivery_shape in operation_delivery_boundary::delivery_evidence_matches_the_retained_state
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
    assert(allowed); // checks retired_prompt_recovery_rule with agent_operation_delivery_client::check_retired_prompt_recovery in operation_delivery_boundary::retired_prompt_checks_exact_detail_and_time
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

pub fn command_delivery_observation_outranks_dispatch() {
    use cma_sandbox_domain::agent_operation_delivery::{CommandDeliverySource, command_delivery_source};
    let pending = command_delivery_source(Some(AgentOperationDelivery::RecoveryRequired));
    let confirmed = command_delivery_source(Some(AgentOperationDelivery::WriteConfirmed));
    let missing = command_delivery_source(None);
    let ghost exact = pending matches CommandDeliverySource::Observed(AgentOperationDelivery::RecoveryRequired)
        && confirmed matches CommandDeliverySource::Observed(AgentOperationDelivery::WriteConfirmed)
        && missing is ReadDispatch;
    assert(exact); // checks command_delivery_source_rule with agent_operation_delivery_client::command_delivery_observation_outranks_dispatch in operation_delivery_boundary::observed_delivery_is_kept_and_absence_requests_dispatch
}

} // verus!
