use cma_sandbox_domain::agent_operation::record_validation::{
    validate_operation_record, OperationRecordEvidence,
};
use cma_sandbox_domain::agent_operation::AgentOperationDelivery;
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

} // verus!
