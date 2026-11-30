use std::path::Path;

use super::exchange::require_mutation_receipt;
use super::HostedAdapter;
use crate::hosted::reply::{valid_git_commit, validate_command_receipts};
use crate::wire::v4::{
    InitializeWorkspaceRequest, InitializeWorkspaceResponse, PublishedWorkspace,
    RemoveWorkspaceRequest, RemoveWorkspaceResponse, WorkspacePlan,
};
use crate::{AdapterError, RuntimeHandle, WorkspaceSource};

pub(super) async fn initialize(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    request: &InitializeWorkspaceRequest,
) -> crate::Result<InitializeWorkspaceResponse> {
    let state = adapter
        .verify_mutation_target(handle, request)
        .await
        .inspect_err(|_| crate::workspace_prepare_observation::inspection())?;
    if request.request.workspace.repository_connection_id.is_some()
        && !adapter
            .inspect_mutation_receiver(handle, request)
            .await
            .inspect_err(|_| crate::workspace_prepare_observation::inspection())?
            .github_repository_scope
    {
        return Err(AdapterError::Unsupported(
            "runtime does not support verified GitHub repository access".into(),
        ));
    }
    let response = crate::workspace_prepare_observation::initialize_rpc(
        adapter.backend.initialize_workspace(handle, request),
    )
    .await?;
    require_mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    validate_published_workspace(
        &state.home_directory,
        &request.request.workspace,
        &response.receipt.workspace,
    )?;
    validate_command_receipts(
        &response.receipt.setup_commands,
        request.request.setup.commands.len(),
    )?;
    Ok(response)
}

pub(super) async fn remove(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    request: &RemoveWorkspaceRequest,
) -> crate::Result<RemoveWorkspaceResponse> {
    adapter.verify_mutation_target(handle, request).await?;
    let response = adapter.backend.remove_workspace(handle, request).await?;
    require_mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if response.receipt.workspace_id != request.request.workspace_id {
        return Err(AdapterError::Rejected(
            "runtime returned another workspace lineage".into(),
        ));
    }
    Ok(response)
}

pub(super) fn validate_published_workspace(
    home: &str,
    plan: &WorkspacePlan,
    workspace: &PublishedWorkspace,
) -> crate::Result<()> {
    let valid_source = match (&plan.source, &workspace.source_commit) {
        (WorkspaceSource::PublicRepositorySnapshot { commit, .. }, Some(source)) => {
            source == commit && valid_git_commit(source)
        }
        (WorkspaceSource::RepositorySnapshot { .. }, Some(source)) => valid_git_commit(source),
        (WorkspaceSource::Init | WorkspaceSource::Clone { .. }, None) => true,
        _ => false,
    };
    if !super::exchange::valid_path_component(&plan.name)
        || workspace.workspace_id != plan.workspace_id
        || workspace.name != plan.name
        || Path::new(&workspace.path) != Path::new(home).join(&plan.name)
        || !valid_git_commit(&workspace.resolved_commit)
        || !valid_source
    {
        crate::workspace_prepare_observation::invalid_receipt();
        return Err(AdapterError::Rejected(
            "runtime returned a mismatched workspace receipt".into(),
        ));
    }
    Ok(())
}
