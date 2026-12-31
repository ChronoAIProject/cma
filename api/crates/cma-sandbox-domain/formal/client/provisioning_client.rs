use cma_sandbox_domain::{execution::{ProvisioningExecution, validate_provisioning_successor}, SandboxModelError};
use vstd::prelude::*;

verus! {

pub fn check_provisioning_execution(execution: ProvisioningExecution) {
    let error = SandboxModelError::InvalidValue { field: "provisioning.execution" };
    let observed = execution.validate();
    let accepted = ProvisioningExecution {
        command_timeout_seconds: 600, total_timeout_seconds: 1800, clone_depth: 1000,
    };
    let late = ProvisioningExecution { total_timeout_seconds: 1801, ..accepted };
    let short = ProvisioningExecution { total_timeout_seconds: 599, ..accepted };
    let accepted_result = accepted.validate();
    let late_result = late.validate();
    let short_result = short.validate();
    assert(accepted_result == Ok(()) && late_result == Err(error) && short_result == Err(error)); // checks provisioning_execution_valid with provisioning_client::check_provisioning_execution in provisioning_execution_limits_and_wire
    assert(observed is Ok ==> 1 <= execution.clone_depth <= 1000
        && 1 <= execution.command_timeout_seconds <= execution.total_timeout_seconds <= 1800);
}

pub fn check_provisioning_successor() {
    let err = SandboxModelError::InvalidValue { field: "provisioning.execution" };
    let retained = ProvisioningExecution {
        command_timeout_seconds: 600, total_timeout_seconds: 1800, clone_depth: 50,
    };
    let changed = ProvisioningExecution { clone_depth: 51, ..retained };
    let added = validate_provisioning_successor(None, Some(retained));
    let replay = validate_provisioning_successor(Some(retained), Some(retained));
    let mutation = validate_provisioning_successor(Some(retained), Some(changed));
    let removal = validate_provisioning_successor(Some(retained), None);
    assert(added == Ok(()) && replay == Ok(()) && mutation == Err(err) && removal == Err(err)); // checks provisioning_execution_successor with provisioning_client::check_provisioning_successor in provisioning_execution_successor_retains_every_pinned_field
}

}
