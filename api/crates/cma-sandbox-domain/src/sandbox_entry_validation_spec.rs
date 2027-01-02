use crate::bootstrap_inputs::provisioning_execution_valid_result;
use crate::sandbox_validation::sandbox_header_result;

verus! {

pub open spec fn sandbox_entry_header_result<F>(
    execution: Option<(u64, u64, u32)>,
    name: &str, max_workspaces: u8, max_agents: u8, revision: u64, status: SandboxStatus,
    failure: Option<&F>, result: Result<(), SandboxEntryRefusal>,
) -> bool {
    let valid_execution = execution is None || (
        execution matches Some((command, total, depth))
        && provisioning_execution_valid_result(command, total, depth, true)
    );
    match result {
        Ok(()) => valid_execution && sandbox_header_result(name, max_workspaces, max_agents, revision, status, failure, Ok(())),
        Err(SandboxEntryRefusal::Execution) => !valid_execution,
        Err(SandboxEntryRefusal::Header(refusal)) =>
            valid_execution && sandbox_header_result(name, max_workspaces, max_agents, revision, status, failure, Err(refusal)),
    }
}

}
