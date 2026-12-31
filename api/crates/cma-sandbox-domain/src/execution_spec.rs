verus! {

pub open spec fn provisioning_execution_bounds(execution: ProvisioningExecution) -> bool {
    1 <= execution.command_timeout_seconds <= 600
        && execution.command_timeout_seconds <= execution.total_timeout_seconds <= 1800
        && 1 <= execution.clone_depth <= 1000
}

pub open spec fn provisioning_execution_valid(
    execution: ProvisioningExecution, result: Result<(), SandboxModelError>,
) -> bool {
    result == if provisioning_execution_bounds(execution) {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "provisioning.execution" })
    }
}

pub open spec fn provisioning_execution_successor(
    current: Option<ProvisioningExecution>,
    next: Option<ProvisioningExecution>,
    result: Result<(), SandboxModelError>,
) -> bool {
    let valid = (current is None || current == next)
        && (next is None || provisioning_execution_bounds(next->Some_0));
    result == if valid {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "provisioning.execution" })
    }
}

}
