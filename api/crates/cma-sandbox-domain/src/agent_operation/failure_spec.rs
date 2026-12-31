use cma_types::{clock::checked::timestamp, resource_access::has_non_whitespace};
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn operation_failure_fields(
    code: Seq<char>, detail: Seq<char>, occurred_at: Seq<char>,
) -> bool {
    &&& has_non_whitespace(code)
    &&& encode_utf8(code).len() <= 128
    &&& has_non_whitespace(detail)
    &&& encode_utf8(detail).len() <= 4096
    &&& !timestamp(encode_utf8(occurred_at), None)
}

pub open spec fn operation_failure_validation_rule(
    failure: &AgentOperationFailure, result: Result<(), SandboxModelError>,
) -> bool {
    let valid = operation_failure_fields(failure.code@, failure.detail@, failure.occurred_at@);
    match result {
        Ok(()) => valid,
        Err(SandboxModelError::InvalidValue { field }) => !valid && field@ == "agent.operation.failure"@,
        _ => false,
    }
}

pub open spec fn operation_failure_construction_rule(
    code: Seq<char>, detail: Seq<char>, occurred_at: Seq<char>,
    result: Result<AgentOperationFailure, SandboxModelError>,
) -> bool {
    let valid = operation_failure_fields(code, detail, occurred_at);
    match result {
        Ok(failure) => valid && failure.code@ == code && failure.detail@ == detail
            && failure.occurred_at@ == occurred_at,
        Err(SandboxModelError::InvalidValue { field }) => !valid && field@ == "agent.operation.failure"@,
        _ => false,
    }
}

}
