use super::failure::operation_failure_fields;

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

pub open spec fn retired_prompt_failure_publication_rule(
    old_failure: Option<AgentOperationFailure>,
    state: AgentOperationDelivery,
    failed_at: Option<String>,
    failure: Option<AgentOperationFailure>,
    at: String,
    result: Result<(), SandboxModelError>,
) -> bool {
    let code = "input_not_written"@;
    let detail = "the retired conversation link refused this prompt before writing it"@;
    &&& state is PreWriteFailed
    &&& failed_at is Some && failed_at->0@ == at@
    &&& if operation_failure_fields(code, detail, at@) {
        &&& result == Ok::<(), SandboxModelError>(())
        &&& failure is Some
        &&& failure->0.code@ == code
        &&& failure->0.detail@ == detail
        &&& failure->0.occurred_at@ == at@
    } else {
        &&& failure == old_failure
        &&& match result {
            Err(SandboxModelError::InvalidValue { field }) => field@ == "agent.operation.failure"@,
            _ => false,
        }
    }
}

} // verus!
