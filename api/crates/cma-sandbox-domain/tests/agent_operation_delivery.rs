use cma_sandbox_domain::SandboxModelError;
use cma_sandbox_domain::agent_operation::{
    AgentOperationDelivery, AgentOperationFailure, AgentOperationIntent, AgentOperationRecord,
};

const FIRST: &str = "2026-01-02T03:04:05Z";
const LATER: &str = "2026-01-02T03:04:06Z";

fn send() -> AgentOperationRecord {
    AgentOperationRecord::new(
        31,
        7,
        16,
        AgentOperationIntent::send_message("retain this input"),
        FIRST.into(),
    )
    .unwrap()
}

fn ambiguous() -> AgentOperationFailure {
    AgentOperationFailure::new(
        "input_write_ambiguous",
        "runtime unavailable: conversation link has retired",
        LATER,
    )
    .unwrap()
}

#[test]
fn operation_actions_preserve_dispatch_custody() {
    let mut record = send();
    assert!(record.blocks_dispatch());
    record.require_recovery(ambiguous()).unwrap();
    let retained = record.clone();
    assert_eq!(
        record.mark_pre_write_failed(ambiguous()),
        Err(SandboxModelError::invalid_value("agent.operation.state"))
    );
    assert_eq!(record, retained);

    record.mark_write_confirmed(LATER.into()).unwrap();
    assert_eq!(record.state, AgentOperationDelivery::WriteConfirmed);
    assert_eq!(record.write_confirmed_at.as_deref(), Some(LATER));
    assert_eq!(record.failure, None);
    assert_eq!(record.failed_at, None);
    assert!(!record.blocks_dispatch());

    assert_eq!(
        record.mark_execution_observed("invalid".into()),
        Err(SandboxModelError::invalid_value("agent.operation"))
    );
    assert_eq!(record.state, AgentOperationDelivery::ExecutionObserved);
    assert_eq!(record.execution_observed_at.as_deref(), Some("invalid"));
}

#[test]
fn operation_record_validation_requires_its_exact_shape() {
    let mut record = send();
    record.mark_execution_observed(LATER.into()).unwrap();
    assert_eq!(record.write_confirmed_at, None);
    assert_eq!(record.validate(), Ok(()));

    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(value["state"], "execution_observed");
    assert!(value.get("write_confirmed_at").is_none());
    assert_eq!(
        serde_json::from_value::<AgentOperationRecord>(value).unwrap(),
        record
    );
    record.execution_observed_at = None;
    assert_eq!(
        record.validate(),
        Err(SandboxModelError::invalid_value("agent.operation.state"))
    );
    record.sequence = 0;
    assert_eq!(
        record.validate(),
        Err(SandboxModelError::invalid_value("agent.operation"))
    );
}

#[test]
fn retired_prompt_recovery_requires_exact_evidence() {
    let mut record = send();
    record.require_recovery(ambiguous()).unwrap();
    let original = record.clone();

    assert_eq!(
        record.recover_retired_prompt_before_write(FIRST.into()),
        Err(SandboxModelError::invalid_value(
            "agent.operation.pre_write_recovery"
        ))
    );
    assert_eq!(record, original);

    record.failure.as_mut().unwrap().detail.push('.');
    let different = record.clone();
    assert_eq!(
        record.recover_retired_prompt_before_write(LATER.into()),
        Err(SandboxModelError::invalid_value(
            "agent.operation.pre_write_recovery"
        ))
    );
    assert_eq!(record, different);

    record = original.clone();
    record
        .recover_retired_prompt_before_write(LATER.into())
        .unwrap();
    assert_eq!(record.state, AgentOperationDelivery::PreWriteFailed);
    assert_eq!(record.failed_at.as_deref(), Some(LATER));
    let failure = record.failure.as_ref().unwrap();
    assert_eq!(failure.code, "input_not_written");
    assert_eq!(
        failure.detail,
        "the retired conversation link refused this prompt before writing it"
    );
    assert_eq!(failure.occurred_at, LATER);

    let mut invalid = original.clone();
    invalid.intent = AgentOperationIntent::SendMessage {
        payload_sha256: "short".into(),
    };
    let invalid_before = invalid.clone();
    assert_eq!(
        invalid.recover_retired_prompt_before_write(LATER.into()),
        Err(SandboxModelError::invalid_value("agent.operation.intent"))
    );
    assert_eq!(invalid, invalid_before);
    let mut wrong_intent = original.clone();
    wrong_intent.intent = AgentOperationIntent::Interrupt;
    let wrong_before = wrong_intent.clone();
    assert_eq!(
        wrong_intent.recover_retired_prompt_before_write(LATER.into()),
        Err(SandboxModelError::invalid_value(
            "agent.operation.pre_write_recovery"
        ))
    );
    assert_eq!(wrong_intent, wrong_before);
    assert_eq!(record.intent, original.intent);
    assert_eq!(record.dispatch_fenced_at, original.dispatch_fenced_at);
    assert_eq!(record.sequence, 31);
}

#[test]
fn operation_record_validation_keeps_evidence_refusal_order() {
    let mut record = send();
    let original = record.clone();
    assert_eq!(record.validate(), Ok(()));

    record.state = AgentOperationDelivery::WriteConfirmed;
    let bad_shape = Err(SandboxModelError::invalid_value("agent.operation.state"));
    assert_eq!(record.validate(), bad_shape);

    record.runtime_generation = 0;
    let bad_evidence = Err(SandboxModelError::invalid_value("agent.operation"));
    assert_eq!(record.validate(), bad_evidence);
    record.intent = AgentOperationIntent::Steer {
        payload_sha256: "short".into(),
    };
    assert_eq!(
        record.validate(),
        Err(SandboxModelError::invalid_value("agent.operation.intent"))
    );

    type Change = fn(&mut AgentOperationRecord);
    let invalid_fields: [Change; 8] = [
        |row| row.sequence = 0,
        |row| row.runtime_generation = 0,
        |row| row.turn_sequence = 0,
        |row| row.dispatch_fenced_at.clear(),
        |row| row.write_confirmed_at = Some("invalid".into()),
        |row| row.execution_observed_at = Some("invalid".into()),
        |row| row.failed_at = Some("invalid".into()),
        |row| {
            row.failure = Some(AgentOperationFailure {
                code: " ".into(),
                detail: "a detail".into(),
                occurred_at: FIRST.into(),
            })
        },
    ];
    for invalidate in invalid_fields {
        let mut row = original.clone();
        invalidate(&mut row);
        assert_eq!(row.validate(), bad_evidence);
    }
}

#[test]
fn operation_confirmations_keep_the_original_stamps_and_refusals() {
    let mut write = send();
    write.require_recovery(ambiguous()).unwrap();
    assert_eq!(
        write.mark_write_confirmed("invalid".into()),
        Err(SandboxModelError::invalid_value("agent.operation"))
    );
    assert_eq!(write.state, AgentOperationDelivery::WriteConfirmed);
    assert_eq!(write.write_confirmed_at.as_deref(), Some("invalid"));
    assert_eq!(write.execution_observed_at, None);
    assert_eq!(write.failed_at, None);
    assert_eq!(write.failure, None);
    let prior = write.clone();
    assert_eq!(
        write.mark_write_confirmed(LATER.into()),
        Err(SandboxModelError::invalid_value("agent.operation.write"))
    );
    assert_eq!(write, prior);

    let mut observed = send();
    observed.mark_write_confirmed(FIRST.into()).unwrap();
    observed.mark_execution_observed(LATER.into()).unwrap();
    assert_eq!(observed.state, AgentOperationDelivery::ExecutionObserved);
    assert_eq!(observed.execution_observed_at.as_deref(), Some(LATER));
    assert_eq!(observed.write_confirmed_at.as_deref(), Some(FIRST));
    assert_eq!(observed.failed_at, None);
    assert_eq!(observed.failure, None);
    let prior = observed.clone();
    assert_eq!(
        observed.mark_execution_observed(FIRST.into()),
        Err(SandboxModelError::invalid_value(
            "agent.operation.execution"
        ))
    );
    assert_eq!(observed, prior);
}

#[test]
fn operation_terminal_delivery_preserves_original_failure_and_refusals() {
    let mut pre_write = send();
    let mut invalid = ambiguous();
    invalid.occurred_at = "invalid".into();
    assert_eq!(
        pre_write.mark_pre_write_failed(invalid.clone()),
        Err(SandboxModelError::invalid_value("agent.operation"))
    );
    assert_eq!(pre_write.state, AgentOperationDelivery::PreWriteFailed);
    assert_eq!(pre_write.failed_at.as_deref(), Some("invalid"));
    assert_eq!(pre_write.failure, Some(invalid));

    let mut recovery = send();
    let first_failure = ambiguous();
    recovery.require_recovery(first_failure.clone()).unwrap();
    assert_eq!(recovery.state, AgentOperationDelivery::RecoveryRequired);
    assert_eq!(recovery.failed_at.as_deref(), Some(LATER));
    assert_eq!(recovery.failure, Some(first_failure));

    let prior = recovery.clone();
    let new_failure = AgentOperationFailure::new("lost", "runtime removed", FIRST).unwrap();
    assert_eq!(
        recovery.require_recovery(new_failure.clone()),
        Err(SandboxModelError::invalid_value("agent.operation.state"))
    );
    assert_eq!(recovery, prior);
    recovery.retire_lost_runtime(new_failure.clone()).unwrap();
    assert_eq!(recovery.state, AgentOperationDelivery::RuntimeLost);
    assert_eq!(recovery.failed_at.as_deref(), Some(FIRST));
    assert_eq!(recovery.failure, Some(new_failure.clone()));

    let mut confirmed = send();
    confirmed.mark_write_confirmed(LATER.into()).unwrap();
    let prior = confirmed.clone();
    assert_eq!(
        confirmed.retire_lost_runtime(new_failure),
        Err(SandboxModelError::invalid_value("agent.operation.state"))
    );
    assert_eq!(confirmed, prior);
}

#[test]
fn operation_construction_preserves_inputs_and_empty_evidence() {
    let intent = AgentOperationIntent::send_message("original input");
    let record = AgentOperationRecord::new(8, 26, 3, intent.clone(), FIRST.into()).unwrap();
    assert_eq!(record.sequence, 8);
    assert_eq!(record.runtime_generation, 26);
    assert_eq!(record.turn_sequence, 3);
    assert_eq!(record.intent, intent);
    assert_eq!(record.state, AgentOperationDelivery::DispatchFenced);
    assert_eq!(record.dispatch_fenced_at, FIRST);
    assert_eq!(record.write_confirmed_at, None);
    assert_eq!(record.execution_observed_at, None);
    assert_eq!(record.failed_at, None);
    assert_eq!(record.failure, None);
    assert_eq!(
        AgentOperationRecord::new(0, 26, 3, intent, "invalid".into()),
        Err(SandboxModelError::invalid_value("agent.operation"))
    );
}
