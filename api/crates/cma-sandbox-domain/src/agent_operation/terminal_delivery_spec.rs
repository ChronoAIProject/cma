verus! {

pub open spec fn operation_terminal_delivery_rule(
    disposition: OperationTerminalDisposition,
    old: (AgentOperationDelivery, Option<String>, Option<AgentOperationFailure>),
    new: (AgentOperationDelivery, Option<String>, Option<AgentOperationFailure>),
    observed: AgentOperationFailure,
    result: Result<(), SandboxModelError>,
) -> bool {
    if old.0 is DispatchFenced || (disposition is RuntimeLost && old.0 is RecoveryRequired) {
        &&& result == Ok::<(), SandboxModelError>(())
        &&& new.0 == match disposition {
            OperationTerminalDisposition::PreWriteFailed => AgentOperationDelivery::PreWriteFailed,
            OperationTerminalDisposition::RecoveryRequired => AgentOperationDelivery::RecoveryRequired,
            OperationTerminalDisposition::RuntimeLost => AgentOperationDelivery::RuntimeLost,
        }
        &&& new.1 is Some && new.1->0@ == observed.occurred_at@
        &&& new.2 == Some(observed)
    } else {
        &&& new == old
        &&& result == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.operation.state" })
    }
}

} // verus!
