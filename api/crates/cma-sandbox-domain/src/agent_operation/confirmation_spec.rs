verus! {

pub open spec fn operation_confirmation_rule(
    kind: OperationConfirmation,
    old: (AgentOperationDelivery, Option<String>, Option<String>, Option<AgentOperationFailure>),
    new: (AgentOperationDelivery, Option<String>, Option<String>, Option<AgentOperationFailure>),
    at: String,
    result: Result<(), SandboxModelError>,
) -> bool {
    if old.0 is DispatchFenced || old.0 is RecoveryRequired
        || (kind is Execution && old.0 is WriteConfirmed) {
        &&& result == Ok::<(), SandboxModelError>(())
        &&& new.0 == if kind is Write { AgentOperationDelivery::WriteConfirmed } else { AgentOperationDelivery::ExecutionObserved }
        &&& new.1 == Some(at)
        &&& new.2 is None
        &&& new.3 is None
    } else {
        &&& new == old
        &&& result == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue {
            field: if kind is Write { "agent.operation.write" } else { "agent.operation.execution" },
        })
    }
}

} // verus!
