use std::future::Future;
use std::path::Path;

use cma_runtime_wire::provider_finality::digest;
use cma_runtime_wire::wire::v4::{
    AgentResourcePlan, PrepareAgentResourcesRequest, PrepareAgentResourcesResponse,
    PreparedAgentResources,
};

use super::agent_resource_policy::{
    branch_suffix_offset, prepared_conversation_matches, prepared_stream_present,
    resource_receipt_matches, ExpectedResources, ObservedResources,
};
use super::exchange_policy::mutation_receipt_matches;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedResourceRefusal {
    MutationReceipt,
    Resources,
    Conversation,
    OutputStream,
}

// formal: blocked — Keep the original custody and receipt order. | Provider mutation, typed Wire receipt, std::path | Read the original target before the provider call, then validate mutation receipt, resources, conversation and stream. | prepared_agent_resources::preparation_reports_the_first_receipt_refusal
pub async fn prepare<E>(
    request: &PrepareAgentResourcesRequest,
    read_target_home: impl Future<Output = Result<String, E>>,
    receive: impl AsyncFnOnce(&str) -> Result<PrepareAgentResourcesResponse, E>,
    refuse: impl FnOnce(PreparedResourceRefusal) -> E,
) -> Result<PrepareAgentResourcesResponse, E> {
    let home = read_target_home.await?;
    let response = receive(&home).await?;
    if !mutation_receipt_matches(
        (request.authority_fence, &request.request.rt_op_id),
        (response.authority_fence, &response.receipt.rt_op_id),
    ) {
        return Err(refuse(PreparedResourceRefusal::MutationReceipt));
    }
    if !validate_receipt(
        &home,
        &request.request.resources,
        &response.receipt.resources,
        None,
    ) {
        return Err(refuse(PreparedResourceRefusal::Resources));
    }
    let observed = &response.receipt.conversation_id;
    if !prepared_conversation_matches(
        request.request.conversation_id.0.as_ref(),
        observed.0.as_ref(),
    ) {
        return Err(refuse(PreparedResourceRefusal::Conversation));
    }
    if !prepared_stream_present(response.receipt.output_stream_id.as_u128()) {
        return Err(refuse(PreparedResourceRefusal::OutputStream));
    }
    Ok(response)
}

// formal: blocked — Compare the original receipt with the exact resource plan. | std::path joins and equality and typed Wire receipts | Preserve Path equality and apply resource_receipt_matches to the actual IDs, branch and bases. | prepared_agent_resources::resource_receipt_keeps_path_and_branch_identity
pub fn validate_receipt(
    home: &str,
    plan: &AgentResourcePlan,
    receipt: &PreparedAgentResources,
    expected_branch_operation: Option<&str>,
) -> bool {
    let expected_worktree = Path::new(home)
        .join(&plan.worktree.workspace)
        .join(".worktrees")
        .join(&plan.worktree.name);
    let expected_home = Path::new(home)
        .join(".cma/agents")
        .join(plan.agent_id.as_str())
        .join("home");
    let branch_operation = worktree_branch_operation(&plan.worktree.name, &receipt.branch);
    resource_receipt_matches(
        ExpectedResources {
            agent: plan.agent_id.as_str(),
            workspace: &plan.worktree.workspace,
            worktree: &plan.worktree.name,
            branch_operation: expected_branch_operation,
            base: &plan.base,
        },
        ObservedResources {
            agent: receipt.agent_id.as_str(),
            worktree_path_matches: Path::new(&receipt.worktree_path) == expected_worktree,
            home_path_matches: Path::new(&receipt.home) == expected_home,
            branch_operation,
            base: &receipt.base_commit,
        },
    )
}

// formal: blocked — Borrow the exact operation at the checked branch suffix. | UTF-8 str slicing and the Wire digest validator | branch_suffix_offset checks the raw prefix before the digest check on the returned borrow. | prepared_agent_resources::resource_receipt_keeps_path_and_branch_identity
pub fn worktree_branch_operation<'a>(name: &str, branch: &'a str) -> Option<&'a str> {
    let start = branch_suffix_offset(name.as_bytes(), branch.as_bytes())?;
    let suffix = branch.get(start..)?;
    if digest(suffix) {
        Some(suffix)
    } else {
        None
    }
}
