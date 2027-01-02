verus! {

pub open spec fn operation_delivery_action_rule(
    state: AgentOperationDelivery,
    action: OperationDeliveryAction,
    allowed: bool,
) -> bool {
    allowed <==> match action {
        OperationDeliveryAction::FailOrRequireRecovery => state is DispatchFenced,
        OperationDeliveryAction::ObserveExecution =>
            state is DispatchFenced || state is WriteConfirmed || state is RecoveryRequired,
        _ => state is DispatchFenced || state is RecoveryRequired,
    }
}

pub open spec fn operation_delivery_shape_rule(
    state: AgentOperationDelivery,
    evidence: OperationDeliveryEvidence,
    valid: bool,
) -> bool {
    let needs_failure = state is PreWriteFailed || state is RecoveryRequired || state is RuntimeLost;
    let forbids_write = state is DispatchFenced || state is PreWriteFailed;
    valid <==> {
        &&& evidence.failed_at == needs_failure
        &&& evidence.failure == needs_failure
        &&& evidence.execution == (state is ExecutionObserved)
        &&& (forbids_write ==> !evidence.write)
        &&& ((state is WriteConfirmed) ==> evidence.write)
    }
}

pub open spec fn retired_prompt_recovery_rule(
    evidence: RetiredPromptEvidence,
    allowed: bool,
) -> bool {
    allowed <==> {
        &&& evidence.state is RecoveryRequired
        &&& evidence.is_send_message
        &&& !evidence.write_confirmed
        &&& !evidence.execution_observed
        &&& match evidence.failure {
            Some((code, detail)) => code@ == "input_write_ambiguous"@
                && detail@ == "runtime unavailable: conversation link has retired"@,
            None => false,
        }
        &&& match (evidence.failed_at, evidence.recovered_at) {
            (Some(failed), Some(recovered)) => failed <= recovered,
            _ => false,
        }
    }
}

pub open spec fn command_delivery_source_rule(
    observed: Option<AgentOperationDelivery>,
    source: CommandDeliverySource,
) -> bool {
    match source {
        CommandDeliverySource::Observed(delivery) => observed == Some(delivery),
        CommandDeliverySource::ReadDispatch => observed is None,
    }
}

} // verus!
