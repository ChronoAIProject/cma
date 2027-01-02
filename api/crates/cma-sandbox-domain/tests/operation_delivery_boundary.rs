use cma_sandbox_domain::agent_operation_delivery::{
    permits_operation_delivery, valid_operation_delivery, valid_retired_prompt_recovery,
    AgentOperationDelivery, OperationDeliveryAction, OperationDeliveryEvidence,
    RetiredPromptEvidence,
};

#[test]
fn dispatch_action_checks_retained_state() {
    assert!(permits_operation_delivery(
        AgentOperationDelivery::DispatchFenced,
        OperationDeliveryAction::HoldDispatch,
    ));
    assert!(!permits_operation_delivery(
        AgentOperationDelivery::RecoveryRequired,
        OperationDeliveryAction::FailOrRequireRecovery,
    ));
    assert!(permits_operation_delivery(
        AgentOperationDelivery::RecoveryRequired,
        OperationDeliveryAction::ConfirmWrite,
    ));
    assert!(!permits_operation_delivery(
        AgentOperationDelivery::WriteConfirmed,
        OperationDeliveryAction::HoldDispatch,
    ));
}

#[test]
fn delivery_evidence_matches_the_retained_state() {
    let state = AgentOperationDelivery::ExecutionObserved;
    let evidence = OperationDeliveryEvidence {
        write: false,
        execution: true,
        failed_at: false,
        failure: false,
    };
    assert!(valid_operation_delivery(state, evidence));
    assert!(!valid_operation_delivery(
        state,
        OperationDeliveryEvidence {
            execution: false,
            ..evidence
        },
    ));
    assert!(!valid_operation_delivery(
        state,
        OperationDeliveryEvidence {
            failure: true,
            ..evidence
        },
    ));
    let value = serde_json::to_value(state).unwrap();
    assert_eq!(value, "execution_observed");
    assert_eq!(
        serde_json::from_value::<AgentOperationDelivery>(value).unwrap(),
        state,
    );
}

#[test]
fn retired_prompt_checks_exact_detail_and_time() {
    let evidence = || RetiredPromptEvidence {
        state: AgentOperationDelivery::RecoveryRequired,
        is_send_message: true,
        write_confirmed: false,
        execution_observed: false,
        failure: Some((
            "input_write_ambiguous",
            "runtime unavailable: conversation link has retired",
        )),
        recovered_at: Some(31),
        failed_at: Some(31),
    };
    assert!(!valid_retired_prompt_recovery(RetiredPromptEvidence {
        recovered_at: Some(30),
        ..evidence()
    }));
    assert!(!valid_retired_prompt_recovery(RetiredPromptEvidence {
        failure: Some((
            "input_write_ambiguous",
            "runtime unavailable: conversation link has retired.",
        )),
        ..evidence()
    }));
    assert!(valid_retired_prompt_recovery(evidence()));
}

#[test]
fn observed_delivery_is_kept_and_absence_requests_dispatch() {
    use cma_sandbox_domain::agent_operation_delivery::{AgentOperationDelivery, CommandDeliverySource, command_delivery_source};

    assert_eq!(
        command_delivery_source(Some(AgentOperationDelivery::RecoveryRequired)),
        CommandDeliverySource::Observed(AgentOperationDelivery::RecoveryRequired),
    );
    assert_eq!(
        command_delivery_source(Some(AgentOperationDelivery::WriteConfirmed)),
        CommandDeliverySource::Observed(AgentOperationDelivery::WriteConfirmed),
    );
    assert_eq!(command_delivery_source(None), CommandDeliverySource::ReadDispatch);
}
