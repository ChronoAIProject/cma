//! Construct the ready Workspace from the original cold Create receipt.
use cma_runtime_wire::wire::v4::PublishedWorkspace;
use layer2_core::profiles::{content_digest, WorkspaceProfileSnapshot};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Sandbox, SandboxStatus, Workspace, WorkspaceStatus, WorkspaceWorkState,
};
use layer2_core::WorkspaceId;

use super::cold_workspace_rules::{cold_workspace_parent_accepts, cold_workspace_receipt_field};
use super::installing_publication::workspace_origin_and_source;

// formal: core — Check the exact parent and receipt fields before constructing and validating the published Workspace. | worker::cold_workspace_rules::cold_workspace_receipt_field
pub fn ready_workspace(
    parent: &Sandbox,
    id: &WorkspaceId,
    profile: &WorkspaceProfileSnapshot,
    published: &PublishedWorkspace,
    at: &str,
) -> Result<Workspace, SandboxStoreError> {
    let invalid = || SandboxStoreError::InvalidTransaction("invalid create Workspace receipt");
    let profile = profile.clone();
    if !cold_workspace_parent_accepts(parent.status)
        || !cold_workspace_receipt_field(
            content_digest(&profile.content).ok().as_deref(),
            &profile.digest,
        )
        || !cold_workspace_receipt_field(Some(id.as_str()), &published.workspace_id)
        || !cold_workspace_receipt_field(
            profile.content.workspace_name().ok().as_deref(),
            &published.name,
        )
    {
        return Err(invalid());
    }
    let (origin, source) = workspace_origin_and_source(parent, &profile, &published.source_commit)
        .ok_or_else(invalid)?;

    let mut workspace = Workspace {
        id: id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin,
        profile,
        name: published.name.clone(),
        path: published.path.clone(),
        source,
        resolved_commit: None,
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(at.to_owned()),
        next_worktree_number: 1,
        created_at: at.to_owned(),
        ready_at: Some(at.to_owned()),
        failed: None,
        removed_at: None,
        revision: 1,
    };
    workspace.work.execution = parent.work.execution;
    workspace
        .record_resolved_commit(published.resolved_commit.clone())
        .map_err(|_| invalid())?;
    workspace
        .validate_for_admission(parent, SandboxStatus::Provisioning)
        .map_err(|_| invalid())?;
    Ok(workspace)
}
