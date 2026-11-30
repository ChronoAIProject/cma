use std::path::Path;

use super::exchange::{require_mutation_receipt, valid_path_component};
use super::HostedAdapter;
use crate::wire::v4::{
    AgentResourcePlan, PrepareAgentResourcesRequest, PrepareAgentResourcesResponse,
    PreparedAgentResources,
};
use crate::{AdapterError, RuntimeHandle};

pub(super) async fn prepare(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    request: &PrepareAgentResourcesRequest,
) -> crate::Result<PrepareAgentResourcesResponse> {
    let state = adapter.verify_mutation_target(handle, request).await?;
    let response = adapter
        .backend
        .prepare_agent_resources(handle, request)
        .await?;
    require_mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    validate_receipt(
        &state.home_directory,
        &request.request.resources,
        &response.receipt.resources,
    )?;
    if response.receipt.conversation_id != request.request.conversation_id
        || !super::agent::valid_conversation(&response.receipt.conversation_id)
    {
        return Err(AdapterError::Rejected(
            "prepared resources returned another conversation".into(),
        ));
    }
    Ok(response)
}

pub(super) fn validate_receipt(
    home: &str,
    plan: &AgentResourcePlan,
    receipt: &PreparedAgentResources,
) -> crate::Result<()> {
    let expected_worktree = Path::new(home)
        .join(&plan.worktree.workspace)
        .join(".worktrees")
        .join(&plan.worktree.name);
    let expected_home = Path::new(home)
        .join(".cma/agents")
        .join(plan.agent_id.as_str())
        .join("home");
    if !valid_path_component(plan.agent_id.as_str())
        || !valid_path_component(&plan.worktree.workspace)
        || !valid_path_component(&plan.worktree.name)
        || receipt.agent_id != plan.agent_id
        || Path::new(&receipt.worktree_path) != expected_worktree
        || Path::new(&receipt.home) != expected_home
        || receipt.branch != format!("cma/{}", plan.worktree.name)
        || !super::super::reply::valid_git_commit(&receipt.base_commit)
        || (super::super::reply::valid_git_commit(&plan.base) && receipt.base_commit != plan.base)
    {
        return Err(AdapterError::Rejected(
            "runtime returned mismatched agent resources".into(),
        ));
    }
    Ok(())
}
