use cma_sandbox_domain::agent_operation::record_validation::{
    initial_operation_record, validate_operation_record, OperationRecordEvidence,
};
use cma_sandbox_domain::agent_operation::{AgentOperationDelivery, AgentOperationIntent};
use cma_sandbox_domain::SandboxModelError;
use cma_types::clock::checked::timestamp;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_operation_record_validation(
    sequence: u64,
    runtime_generation: u64,
    turn_sequence: u64,
    at: &str,
    state: AgentOperationDelivery,
) {
    let record = OperationRecordEvidence {
        sequence,
        runtime_generation,
        turn_sequence,
        state,
        dispatch_fenced_at: at,
        write_confirmed_at: None,
        execution_observed_at: None,
        failed_at: None,
        failure: None,
    };
    let result = validate_operation_record(record);
    let ghost expected = if sequence == 0 || runtime_generation == 0 || turn_sequence == 0
        || timestamp(encode_utf8(at@), None) {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.operation" })
    } else if state is DispatchFenced {
        Ok::<(), SandboxModelError>(())
    } else {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.operation.state" })
    };
    assert(result == expected); // checks operation_record_validation_rule with agent_operation_record_validation_client::check_operation_record_validation in agent_operation_delivery::operation_record_validation_keeps_evidence_refusal_order
}

pub fn check_initial_operation_record(
    sequence: u64, runtime_generation: u64, turn_sequence: u64, intent: AgentOperationIntent,
    at: String,
) {
    let ghost observed_intent = intent;
    let ghost observed_at = at;
    let record = initial_operation_record(sequence, runtime_generation, turn_sequence, intent, at);
    let ghost exact =
        (record.sequence, record.runtime_generation, record.turn_sequence) == (sequence, runtime_generation, turn_sequence)
        && record.intent == observed_intent && record.dispatch_fenced_at == observed_at
        && record.state is DispatchFenced && record.write_confirmed_at is None
        && record.execution_observed_at is None && record.failed_at is None && record.failure is None;
    assert(exact); // checks initial_operation_record_rule with agent_operation_record_validation_client::check_initial_operation_record in agent_operation_delivery::operation_construction_preserves_inputs_and_empty_evidence
}

} // verus!
