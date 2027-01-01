verus! {

pub open spec fn agent_list_filter_rule(
    sandbox: Option<&SandboxId>, workspace: Option<&WorkspaceId>, status: Option<AgentStatus>,
    actual_sandbox: &SandboxId, actual_workspace: &WorkspaceId, actual_status: AgentStatus,
    result: bool,
) -> bool {
    result <==> (sandbox is None || sandbox->Some_0.0@ == actual_sandbox.0@)
        && (workspace is None || workspace->Some_0.0@ == actual_workspace.0@)
        && (status is None || status->Some_0 == actual_status)
}

pub open spec fn agent_observations_empty_rule<Source, Usage, Task>(
    working_directory: Option<&str>, description: Option<&str>, source: Option<&Source>,
    setup_preview: bool, usage: Option<&Usage>, task: Option<&Task>, result: bool,
) -> bool {
    result <==> working_directory is None && description is None && source is None
        && !setup_preview && usage is None && task is None
}

}
