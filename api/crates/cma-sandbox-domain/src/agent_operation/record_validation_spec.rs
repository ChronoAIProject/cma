use crate::agent_operation::failure::operation_failure_fields;
use crate::agent_operation_delivery::operation_delivery_shape_rule;
use cma_types::clock::checked::timestamp;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn optional_operation_timestamp_valid(value: Option<&str>) -> bool {
    match value {
        Some(at) => !timestamp(encode_utf8(at@), None),
        None => true,
    }
}

pub open spec fn operation_record_fields_valid(record: OperationRecordEvidence<'_>) -> bool {
    &&& record.sequence > 0 && record.runtime_generation > 0 && record.turn_sequence > 0
    &&& !timestamp(encode_utf8(record.dispatch_fenced_at@), None)
    &&& optional_operation_timestamp_valid(record.write_confirmed_at)
    &&& optional_operation_timestamp_valid(record.execution_observed_at)
    &&& optional_operation_timestamp_valid(record.failed_at)
    &&& match record.failure {
        Some(failure) => operation_failure_fields(failure.code@, failure.detail@, failure.occurred_at@),
        None => true,
    }
}

pub open spec fn operation_record_validation_rule(
    record: OperationRecordEvidence<'_>, result: Result<(), SandboxModelError>,
) -> bool {
    if !operation_record_fields_valid(record) {
        result == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.operation" })
    } else if !operation_delivery_shape_rule(record.state, OperationDeliveryEvidence {
        write: record.write_confirmed_at is Some,
        execution: record.execution_observed_at is Some,
        failed_at: record.failed_at is Some,
        failure: record.failure is Some,
    }, true) {
        result == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.operation.state" })
    } else {
        result == Ok::<(), SandboxModelError>(())
    }
}

pub open spec fn initial_operation_record_rule(
    sequence: u64, runtime_generation: u64, turn_sequence: u64, intent: AgentOperationIntent,
    dispatch_fenced_at: String, record: AgentOperationRecord,
) -> bool {
    &&& record.sequence == sequence
    &&& record.runtime_generation == runtime_generation
    &&& record.turn_sequence == turn_sequence
    &&& record.intent == intent
    &&& record.state is DispatchFenced
    &&& record.dispatch_fenced_at == dispatch_fenced_at
    &&& record.write_confirmed_at is None
    &&& record.execution_observed_at is None
    &&& record.failed_at is None
    &&& record.failure is None
}

} // verus!
