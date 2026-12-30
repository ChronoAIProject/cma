use super::ExecutionOperation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("input_checks_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == share_revision_rule(share_revisions, invalid_identity)))]
pub fn validate_share_revisions<E>(
    share_revisions: Option<(u64, u64)>,
    invalid_identity: E,
) -> Result<(), E> {
    match share_revisions {
        Some((share, policy)) if share > policy => Err(invalid_identity),
        _ => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == member_audience_rule(execution, runtime, audience_mismatch)))]
pub fn validate_member_audience<E>(
    execution: bool,
    runtime: bool,
    audience_mismatch: E,
) -> Result<(), E> {
    if execution != runtime {
        return Err(audience_mismatch);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == barrier_request_rule(protocol, supported_protocol, execution, runtime, unsupported, audience_mismatch)))]
pub fn validate_barrier_request<E>(
    protocol: u32,
    supported_protocol: u32,
    execution: bool,
    runtime: bool,
    unsupported: E,
    audience_mismatch: E,
) -> Result<(), E> {
    if protocol != supported_protocol {
        return Err(unsupported);
    }
    validate_member_audience(execution, runtime, audience_mismatch)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == execution_capability_rule(operation, prompt, approval, agent)))]
pub fn execution_capability<C>(
    operation: ExecutionOperation,
    prompt: C,
    approval: C,
    agent: C,
) -> C {
    match operation {
        ExecutionOperation::Prompt
        | ExecutionOperation::RecoverablePrompt
        | ExecutionOperation::Steer => prompt,
        ExecutionOperation::PermissionAnswer => approval,
        ExecutionOperation::Configure | ExecutionOperation::ContextChange => agent,
    }
}
