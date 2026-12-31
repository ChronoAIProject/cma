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
    assert_eq!(record.failure.as_ref().unwrap().code, "input_not_written");
    assert_eq!(record.intent, original.intent);
    assert_eq!(record.dispatch_fenced_at, original.dispatch_fenced_at);
    assert_eq!(record.sequence, 31);
}
