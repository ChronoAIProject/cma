use cma_sandbox_domain::agent_read_filter::{agent_list_filter, agent_observations_empty};
use cma_sandbox_domain::status::AgentStatus;
use cma_types::{SandboxId, WorkspaceId};
use vstd::prelude::*;

verus! {

pub fn check_agent_list_filter(sandbox: &SandboxId, workspace: &WorkspaceId, other: &WorkspaceId)
    requires workspace.0@ != other.0@,
{
    let exact = agent_list_filter(
        Some(sandbox), Some(workspace), Some(AgentStatus::Ready), sandbox, workspace, AgentStatus::Ready,
    );
    let wrong_workspace = agent_list_filter(
        Some(sandbox), Some(workspace), Some(AgentStatus::Ready), sandbox, other, AgentStatus::Ready,
    );
    assert(exact && !wrong_workspace); // checks agent_list_filter_rule with agent_read_filter_client::check_agent_list_filter in agent_read_filter::inventory_checks_each_original_filter
}

pub fn check_agent_observations_empty(task: &u64) {
    let empty = agent_observations_empty::<u64, u64, u64>(None, None, None, false, None, None);
    let task = agent_observations_empty::<u64, u64, u64>(None, None, None, false, None, Some(task));
    assert(empty && !task); // checks agent_observations_empty_rule with agent_read_filter_client::check_agent_observations_empty in agent_read_filter::observation_empty_requires_all_six_fields_absent
}

}
