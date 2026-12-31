use cma_runtime_wire::WorkspaceSource;
use cma_sandbox_adapter::memory_preparation::{
    prepared_agent_without_credential, prepared_workspace_without_credential,
};
use vstd::prelude::*;

verus! {

pub fn check_prepared_agent_without_credential(installation_ready: bool, prepared_install: bool) {
    let allowed = prepared_agent_without_credential(installation_ready, prepared_install);
    assert(!allowed == (!installation_ready || !prepared_install)); // checks prepared_agent_without_credential_rule with check_prepared_agent_without_credential in memory_preparation::prepared_agent_requires_installed_preparation
    let missing = prepared_agent_without_credential(true, false);
    let complete = prepared_agent_without_credential(true, true);
    assert(!missing && complete);
}

pub fn check_prepared_workspace_without_credential(
    name: &str, source: &WorkspaceSource, repository_connection: bool, setup_commands: bool,
    installation_ready: bool, prepared_install: bool,
) {
    let allowed = prepared_workspace_without_credential(
        name, source, repository_connection, setup_commands, installation_ready, prepared_install,
    );
    assert(!allowed == (name@ != "workspace"@ || !(source is Init) || repository_connection // checks prepared_workspace_without_credential_rule with check_prepared_workspace_without_credential in memory_preparation::only_the_exact_default_empty_workspace_may_use_preparation
        || setup_commands || !installation_ready || !prepared_install));
    let source = WorkspaceSource::Init;
    let default = prepared_workspace_without_credential("workspace", &source, false, false, true, true);
    let has_commands = prepared_workspace_without_credential("workspace", &source, false, true, true, true);
    assert(default && !has_commands);
}

}
