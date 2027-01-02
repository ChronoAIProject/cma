verus! {

pub open spec fn revived_agent_commands_rule(
    status: AgentStatus, commands: RevivedAgentCommands,
) -> bool {
    &&& (commands is Runnable) == (status is Ready)
    &&& (commands is Unavailable) == (status is Failed)
}

} // verus!
