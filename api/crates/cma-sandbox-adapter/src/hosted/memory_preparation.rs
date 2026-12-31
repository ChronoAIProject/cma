use cma_runtime_wire::WorkspaceSource;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("memory_preparation_spec.rs");

// Rule — Prepared Agent work may proceed without credentials only after installed preparation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures prepared_agent_without_credential_rule(installation_ready, prepared_install, allowed)))]
pub fn prepared_agent_without_credential(installation_ready: bool, prepared_install: bool) -> bool {
    installation_ready && prepared_install
}

// Rule — Only the exact default empty workspace may use the prepared Agent exception.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures prepared_workspace_without_credential_rule(
    name, source, repository_connection, setup_commands, installation_ready, prepared_install, allowed,
)))]
pub fn prepared_workspace_without_credential(
    name: &str,
    source: &WorkspaceSource,
    repository_connection: bool,
    setup_commands: bool,
    installation_ready: bool,
    prepared_install: bool,
) -> bool {
    name == "workspace"
        && matches!(source, WorkspaceSource::Init)
        && !repository_connection
        && !setup_commands
        && prepared_agent_without_credential(installation_ready, prepared_install)
}
