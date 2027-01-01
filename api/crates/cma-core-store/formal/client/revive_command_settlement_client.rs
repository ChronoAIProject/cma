use cma_core_store::sandbox_transactions::revive_command_settlement_rules::revived_agent_commands;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {
    pub fn only_ready_and_failed_agents_are_settled() {
        let ready = revived_agent_commands(AgentStatus::Ready);
        let failed = revived_agent_commands(AgentStatus::Failed);
        let paused = revived_agent_commands(AgentStatus::Paused);
        let working = revived_agent_commands(AgentStatus::Working);
        assert(ready is Runnable && failed is Unavailable && paused is Refused && working is Refused); // checks revived_agent_commands_rule with revive_command_settlement_client::only_ready_and_failed_agents_are_settled in revive_command_settlement::only_a_ready_agent_may_run_its_commands
    }
}
