verus! {

pub open spec fn share_revision_rule<E>(
    share_revisions: Option<(u64, u64)>, invalid_identity: E,
) -> Result<(), E> {
    match share_revisions {
        Some((share, policy)) if share > policy => Err(invalid_identity),
        _ => Ok(()),
    }
}

pub open spec fn member_audience_rule<E>(execution: bool, runtime: bool, audience_mismatch: E) -> Result<(), E> {
    if execution == runtime { Ok(()) } else { Err(audience_mismatch) }
}

pub open spec fn barrier_request_rule<E>(
    protocol: u32, supported_protocol: u32, execution: bool, runtime: bool,
    unsupported: E, audience_mismatch: E,
) -> Result<(), E> {
    if protocol != supported_protocol {
        Err(unsupported)
    } else {
        member_audience_rule(execution, runtime, audience_mismatch)
    }
}

pub open spec fn execution_capability_rule<C>(operation: ExecutionOperation, prompt: C, approval: C, agent: C) -> C {
    if operation is PermissionAnswer {
        approval
    } else if operation is Configure || operation is ContextChange {
        agent
    } else {
        prompt
    }
}
}
