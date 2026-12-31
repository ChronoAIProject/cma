use super::AgentOperationFailure;
use crate::SandboxModelError;
use cma_types::{nonblank, seconds_from_rfc3339};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("failure_spec.rs");

/// Check a retained failure's original code, detail and UTC timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_failure_validation_rule(
    failure, result
)))]
pub fn validate_operation_failure(failure: &AgentOperationFailure) -> Result<(), SandboxModelError> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("agent.operation.failure"); }
    if !nonblank(failure.code.as_str())
        || failure.code.as_str().as_bytes().len() > 128
        || !nonblank(failure.detail.as_str())
        || failure.detail.as_str().as_bytes().len() > 4 * 1024
        || seconds_from_rfc3339(failure.occurred_at.as_str()).is_none()
    {
        return Err(SandboxModelError::InvalidValue { field: "agent.operation.failure" });
    }
    Ok(())
}

/// Initialise the retained failure from the actual converted inputs and check it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_failure_construction_rule(
    code@, detail@, occurred_at@, result
)))]
pub fn build_operation_failure(
    code: String,
    detail: String,
    occurred_at: String,
) -> Result<AgentOperationFailure, SandboxModelError> {
    let failure = AgentOperationFailure { code, detail, occurred_at };
    validate_operation_failure(&failure)?;
    Ok(failure)
}
