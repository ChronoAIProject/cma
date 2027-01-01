use cma_sandbox_domain::agent_operation::{
    failure::{build_operation_failure, validate_operation_failure},
    AgentOperationFailure,
};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_failure_validation(failure: &AgentOperationFailure)
    requires failure.code@.len() == 0,
{
    let result = validate_operation_failure(failure);
    proof { reveal_strlit("agent.operation.failure"); }
    assert(match result { Err(SandboxModelError::InvalidValue { field }) => field@ == "agent.operation.failure"@, _ => false }); // checks operation_failure_validation_rule with agent_operation_failure_client::check_failure_validation in agent_operation_failure::operation_failure_retains_exact_fields_and_refuses_invalid_values
}

pub fn check_failure_construction(code: String, detail: String, timestamp: String) {
    let ghost original_code = code@;
    let ghost original_detail = detail@;
    let ghost original_timestamp = timestamp@;
    let result = build_operation_failure(code, detail, timestamp);
    assert(match result { Ok(failure) => (failure.code@, failure.detail@, failure.occurred_at@) == (original_code, original_detail, original_timestamp), Err(_) => true }); // checks operation_failure_construction_rule with agent_operation_failure_client::check_failure_construction in agent_operation_failure::operation_failure_retains_exact_fields_and_refuses_invalid_values
}

}
