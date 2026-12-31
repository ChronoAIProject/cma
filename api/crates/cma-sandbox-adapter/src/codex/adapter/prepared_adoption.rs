use cma_runtime_wire::{
    runtime::DEFAULT_HOME_DIRECTORY,
    runtime_failure::WireValueError,
    wire::v4,
};

use super::super::{
    home::expected_home,
    prepared_adoption_policy::{
        prepared_receipt_allowed, prepared_request_allowed, PreparedAdoptionIdentity,
    },
    prepared_paths::prepared_worktree_path,
};

// formal: core — Check the issued request before polling the provider future and validate the returned evidence. | provider future | prepared_request_allowed gates polling and the receipt rule gates return. | codex::prepared_adoption_policy::prepared_receipt_allowed
pub async fn checked_prepared_adoption<E: From<WireValueError>>(
    request: &v4::PrepareAgentResourcesRequest,
    effect: impl std::future::Future<Output = Result<v4::PrepareAgentResourcesResponse, E>>,
) -> Result<v4::PrepareAgentResourcesResponse, E> {
    let payload = &request.request;
    let plan = &payload.resources;
    if !prepared_request_allowed(
        request.authority_fence,
        &payload.rt_op_id,
        plan.agent_id.as_str(),
        &plan.worktree.workspace,
        &plan.worktree.name,
    ) {
        return Err(WireValueError::Rejected(
            "prepared Agent adoption requires an exact operation and resource identity".into(),
        )
        .into());
    }

    let response = effect.await?;
    let resources = &response.receipt.resources;
    let home = expected_home(&plan.agent_id);
    let worktree = prepared_worktree_path(
        DEFAULT_HOME_DIRECTORY,
        &plan.worktree.workspace,
        &plan.worktree.name,
    );
    if !prepared_receipt_allowed(
        PreparedAdoptionIdentity {
            fence: request.authority_fence,
            operation: &payload.rt_op_id,
            conversation: payload.conversation_id.0.as_ref(),
            agent: plan.agent_id.as_str(),
            home: &home,
            worktree: &worktree,
        },
        PreparedAdoptionIdentity {
            fence: response.authority_fence,
            operation: &response.receipt.rt_op_id,
            conversation: response.receipt.conversation_id.0.as_ref(),
            agent: resources.agent_id.as_str(),
            home: &resources.home,
            worktree: &resources.worktree_path,
        },
        response.receipt.output_stream_id.as_u128(),
        &plan.worktree.name,
        &resources.branch,
        &resources.base_commit,
    ) {
        return Err(WireValueError::Rejected(
            "runtime returned mismatched prepared Agent adoption evidence".into(),
        )
        .into());
    }
    Ok(response)
}
