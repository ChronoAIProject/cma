use cma_core_store::sandbox_transactions::revive_command_settlement_rules::{
    revived_agent_commands, RevivedAgentCommands,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn only_a_ready_agent_may_run_its_commands() {
    for (status, commands) in [
        (AgentStatus::Ready, RevivedAgentCommands::Runnable),
        (AgentStatus::Failed, RevivedAgentCommands::Unavailable),
        (AgentStatus::Starting, RevivedAgentCommands::Refused),
        (AgentStatus::Working, RevivedAgentCommands::Refused),
        (AgentStatus::WaitingApproval, RevivedAgentCommands::Refused),
        (AgentStatus::Paused, RevivedAgentCommands::Refused),
        (AgentStatus::Stopping, RevivedAgentCommands::Refused),
        (AgentStatus::Stopped, RevivedAgentCommands::Refused),
        (AgentStatus::Restarting, RevivedAgentCommands::Refused),
        (AgentStatus::Deleting, RevivedAgentCommands::Refused),
        (AgentStatus::Deleted, RevivedAgentCommands::Refused),
    ] {
        assert_eq!(revived_agent_commands(status), commands, "{status:?}");
    }
}
