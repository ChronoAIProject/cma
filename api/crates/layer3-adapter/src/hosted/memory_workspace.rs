use std::collections::BTreeSet;

use super::process;
use super::state::{digest, runtime_home, safe_identity, successful_commands};
use super::MemoryRuntime;
use crate::wire::v4::{
    InitializeWorkspacePayload, InitializeWorkspaceReceipt, PublishedWorkspace,
    RemoveWorkspacePayload, RemoveWorkspaceReceipt, WorkspacePlan,
};
use crate::{AdapterError, WorkspaceSource};

pub(super) fn plan(
    runtime: &MemoryRuntime,
    workspace: &WorkspacePlan,
) -> crate::Result<PublishedWorkspace> {
    if !safe_identity(&workspace.workspace_id)
        || !safe_identity(&workspace.name)
        || runtime.removed_workspaces.contains(&workspace.workspace_id)
        || runtime.workspaces.contains_key(&workspace.name)
        || runtime
            .workspaces
            .values()
            .any(|existing| existing.workspace_id == workspace.workspace_id)
    {
        return Err(AdapterError::Rejected(
            "workspace lineage is removed, invalid, or already published".into(),
        ));
    }
    if !(1..=1_000).contains(&workspace.clone_depth) {
        return Err(AdapterError::Rejected(
            "invalid workspace clone depth".into(),
        ));
    }
    if workspace.repository_connection_id.is_some() {
        return Err(AdapterError::Unsupported(
            "repository-scoped credential route".into(),
        ));
    }
    let (source, source_commit) = match &workspace.source {
        WorkspaceSource::Clone { url, reference }
        | WorkspaceSource::RepositorySnapshot { url, reference } => {
            if url.is_empty() || reference.as_ref().is_some_and(String::is_empty) {
                return Err(AdapterError::Rejected("invalid workspace source".into()));
            }
            let source = format!("{url}:{}", reference.as_deref().unwrap_or("default"));
            let source_commit =
                matches!(workspace.source, WorkspaceSource::RepositorySnapshot { .. })
                    .then(|| digest(source.as_bytes())[..40].to_owned());
            (source, source_commit)
        }
        WorkspaceSource::PublicRepositorySnapshot { url, commit } => {
            if crate::public_repository_archive_url(url, commit).is_none() {
                return Err(AdapterError::Rejected(
                    "invalid workspace source commit".into(),
                ));
            }
            (format!("{url}:{commit}"), Some(commit.clone()))
        }
        WorkspaceSource::Init => (format!("init:{}", workspace.name), None),
    };
    Ok(PublishedWorkspace {
        workspace_id: workspace.workspace_id.clone(),
        name: workspace.name.clone(),
        path: format!("{}/{}", runtime_home(runtime), workspace.name),
        resolved_commit: digest(source.as_bytes())[..40].to_owned(),
        source_commit,
    })
}

pub(super) fn initialize(
    runtime: &mut MemoryRuntime,
    request: &InitializeWorkspacePayload,
) -> crate::Result<InitializeWorkspaceReceipt> {
    super::state::require_credential(runtime)?;
    super::bootstrap::validate_commands(&request.setup)?;
    let workspace = plan(runtime, &request.workspace)?;
    let setup_commands = successful_commands(&request.setup.commands);
    runtime
        .workspaces
        .insert(workspace.name.clone(), workspace.clone());
    Ok(InitializeWorkspaceReceipt {
        rt_op_id: request.rt_op_id.clone(),
        workspace,
        setup_commands,
    })
}

pub(super) fn remove(
    runtime: &mut MemoryRuntime,
    request: &RemoveWorkspacePayload,
) -> crate::Result<RemoveWorkspaceReceipt> {
    if !safe_identity(&request.workspace_id) || !safe_identity(&request.name) {
        return Err(AdapterError::Rejected(
            "invalid workspace removal identity".into(),
        ));
    }
    if let Some(workspace) = runtime.workspaces.get(&request.name) {
        if workspace.workspace_id != request.workspace_id {
            return Err(AdapterError::OperationIdentityConflict(
                "workspace name belongs to another lineage".into(),
            ));
        }
    } else if runtime
        .workspaces
        .values()
        .any(|workspace| workspace.workspace_id == request.workspace_id)
    {
        return Err(AdapterError::OperationIdentityConflict(
            "workspace lineage belongs to another name".into(),
        ));
    }
    let slots: BTreeSet<_> = request.agent_slots.iter().collect();
    if slots.len() != request.agent_slots.len()
        || slots.iter().any(|slot| !safe_identity(slot.as_str()))
        || runtime.worktrees.iter().any(|((workspace, _), resource)| {
            (workspace == &request.name) != slots.contains(&resource.agent_id)
        })
    {
        return Err(AdapterError::Rejected(
            "workspace removal has an invalid child set".into(),
        ));
    }
    for slot in slots {
        process::purge(runtime, slot);
    }
    retire(runtime, &request.name);
    runtime
        .removed_workspaces
        .insert(request.workspace_id.clone());
    Ok(RemoveWorkspaceReceipt {
        rt_op_id: request.rt_op_id.clone(),
        workspace_id: request.workspace_id.clone(),
    })
}

pub(super) fn retire(runtime: &mut MemoryRuntime, name: &str) {
    if let Some(workspace) = runtime.workspaces.remove(name) {
        runtime.removed_workspaces.insert(workspace.workspace_id);
    }
}
