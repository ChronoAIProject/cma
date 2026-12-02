use super::*;

pub(super) async fn checked_prepared_adoption(
    request: &v4::PrepareAgentResourcesRequest,
    effect: impl std::future::Future<Output = Result<v4::PrepareAgentResourcesResponse>>,
) -> Result<v4::PrepareAgentResourcesResponse> {
    let payload = &request.request;
    let plan = &payload.resources;
    let component = |value: &str| {
        crate::provider_finality::identifier(value)
            && matches!(
                std::path::Path::new(value).components().next(),
                Some(std::path::Component::Normal(part)) if part == value
            )
    };
    if request.authority_fence == 0
        || !crate::provider_finality::digest(&payload.rt_op_id)
        || !component(plan.agent_id.as_str())
        || !component(&plan.worktree.workspace)
        || !component(&plan.worktree.name)
    {
        return Err(crate::AdapterError::Rejected(
            "prepared Agent adoption requires an exact operation and resource identity".into(),
        ));
    }

    let response = effect.await?;
    let resources = &response.receipt.resources;
    let home = home::expected_home(&plan.agent_id);
    let worktree = format!(
        "{}/{}/.worktrees/{}",
        crate::DEFAULT_HOME_DIRECTORY,
        plan.worktree.workspace,
        plan.worktree.name
    );
    if response.authority_fence != request.authority_fence
        || response.receipt.rt_op_id != payload.rt_op_id
        || response.receipt.conversation_id != payload.conversation_id
        || response.receipt.output_stream_id.is_nil()
        || resources.agent_id != plan.agent_id
        || resources.home != home
        || resources.worktree_path != worktree
        || !matches_worktree_branch(&plan.worktree.name, &resources.branch)
        || !matches!(resources.base_commit.len(), 40 | 64)
        || !is_lower_hex(&resources.base_commit)
    {
        return Err(crate::AdapterError::Rejected(
            "runtime returned mismatched prepared Agent adoption evidence".into(),
        ));
    }
    Ok(response)
}
