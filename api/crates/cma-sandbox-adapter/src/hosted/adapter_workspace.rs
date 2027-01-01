//! Workspace mutation sequencing and the exact receipt checks.
use super::{
    adapter::{command_receipts, mutation_receipt, Refusal},
    adapter_access::workspace_lineage,
    exchange_policy::path_component,
    reply_policy::hosted_git_revision_id_valid,
};
use cma_runtime_wire::{wire::v4::*, workspace::WorkspaceSource};
use std::{future::Future, path::Path};

// formal: blocked — Keep the original Home and capability probes ahead of provider dispatch. | Mongo-free provider transport Future and std::path | workspace_lineage owns the exact retained identity. | hosted::adapter::workspace::receipt_order_tests::v4_hosted_records_reopen_before_workspace_initialization
pub async fn initialize<Home: AsRef<str>, E: From<Refusal>>(
    request: &InitializeWorkspaceRequest,
    home: impl Future<Output = Result<Home, E>>,
    capability: impl AsyncFnOnce() -> Result<bool, E>,
    dispatch: impl AsyncFnOnce() -> Result<InitializeWorkspaceResponse, E>,
    invalid_receipt: impl FnOnce(),
) -> Result<InitializeWorkspaceResponse, E> {
    let home = home.await?;
    if request.request.workspace.repository_connection_id.is_some() && !capability().await? {
        return Err(Refusal::Unsupported(
            "runtime does not support verified GitHub repository access",
        )
        .into());
    }
    let response = dispatch().await?;
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    validate_published_workspace(
        home.as_ref(),
        &request.request.workspace,
        &response.receipt.workspace,
        invalid_receipt,
    )?;
    command_receipts(
        &response.receipt.setup_commands,
        request.request.setup.commands.len(),
    )?;
    Ok(response)
}

// formal: blocked — Retain the original verified target and request order. | Provider removal Future and typed Wire result | mutation_receipt and workspace_lineage require the same operation and workspace. | hosted::receipt_tests
pub async fn remove<E: From<Refusal>>(
    request: &RemoveWorkspaceRequest,
    target: impl Future<Output = Result<(), E>>,
    dispatch: impl AsyncFnOnce() -> Result<RemoveWorkspaceResponse, E>,
) -> Result<RemoveWorkspaceResponse, E> {
    target.await?;
    let response = dispatch().await?;
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if !workspace_lineage(
        &request.request.workspace_id,
        &response.receipt.workspace_id,
    ) {
        return Err(Refusal::Rejected("runtime returned another workspace lineage").into());
    }
    Ok(response)
}

// formal: blocked — Compare the observed path to the original Home join. | std::path and Wire workspace source enum | workspace_lineage and hosted_git_revision_id_valid use the original ID and commit. | v4_hosted_receiver_observes_typed_workspace_and_open_readbacks
pub fn validate_published_workspace<E: From<Refusal>>(
    home: &str,
    plan: &WorkspacePlan,
    workspace: &PublishedWorkspace,
    invalid_receipt: impl FnOnce(),
) -> Result<(), E> {
    let valid_commit = |text: &str| hosted_git_revision_id_valid(text.as_bytes());
    let valid_source = match (&plan.source, &workspace.source_commit) {
        (WorkspaceSource::PublicRepositorySnapshot { commit, .. }, Some(source)) => {
            source == commit && valid_commit(source)
        }
        (WorkspaceSource::RepositorySnapshot { .. }, Some(source)) => valid_commit(source),
        (WorkspaceSource::Init | WorkspaceSource::Clone { .. }, None) => true,
        _ => false,
    };
    if !path_component(plan.name.as_bytes())
        || !workspace_lineage(&plan.workspace_id, &workspace.workspace_id)
        || workspace.name != plan.name
        || Path::new(&workspace.path) != Path::new(home).join(&plan.name)
        || !valid_commit(&workspace.resolved_commit)
        || !valid_source
    {
        invalid_receipt();
        return Err(Refusal::Rejected("runtime returned a mismatched workspace receipt").into());
    }
    Ok(())
}
