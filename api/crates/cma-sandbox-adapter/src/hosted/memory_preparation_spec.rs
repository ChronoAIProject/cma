verus! {

pub open spec fn prepared_agent_without_credential_rule(installation_ready: bool, prepared_install: bool, allowed: bool) -> bool {
    allowed == (installation_ready && prepared_install)
}

pub open spec fn prepared_workspace_without_credential_rule(
    name: &str,
    source: &WorkspaceSource,
    repository_connection: bool,
    setup_commands: bool,
    installation_ready: bool,
    prepared_install: bool,
    allowed: bool,
) -> bool {
    allowed == (name@ == "workspace"@ && source is Init && !repository_connection
        && !setup_commands && installation_ready && prepared_install)
}

}
