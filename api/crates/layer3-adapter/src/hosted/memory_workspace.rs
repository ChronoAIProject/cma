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

#[cfg(test)]
mod workspace_lifecycle_tests {
    use std::collections::BTreeMap;

    use super::super::{
        lifecycle_tests::{bootstrap_request, credential, envelope, fixture, open, open_request},
        state, HostedMutation,
    };
    use crate::wire::v4::{
        CommandPlan, InitializeWorkspacePayload, RemoveWorkspacePayload,
        RestoreAndReopenBatchPayload, WorkspacePlan,
    };
    use crate::{AdapterError, SandboxAdapter};

    #[tokio::test]
    async fn v4_hosted_records_reopen_before_workspace_initialization() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let bootstrap = bootstrap_request(&receiver, "fixture-workspace-recovery");
        adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        let mut reopen = envelope(
            &receiver,
            None,
            4,
            RestoreAndReopenBatchPayload {
                rt_op_id: state::digest(b"fixture-workspace-reopen"),
                credential: credential(),
                pending_dir_tombstones: vec![],
                agents: vec![],
            },
        );
        adapter
            .restore_and_reopen_batch(&handle, &reopen)
            .await
            .unwrap();
        assert!(backend.workspace_recovery_requests().is_empty());

        backend.record_workspace_recovery_requests();
        reopen.authority_fence = 5;
        adapter
            .restore_and_reopen_batch(&handle, &reopen)
            .await
            .unwrap();
        let initialize = envelope(
            &receiver,
            None,
            6,
            InitializeWorkspacePayload {
                rt_op_id: state::digest(b"fixture-recovered-workspace"),
                workspace: WorkspacePlan {
                    workspace_id: "recovered-workspace-id".into(),
                    name: "recovered".into(),
                    ..bootstrap.request.default_workspace
                },
                setup: bootstrap.request.install,
            },
        );
        adapter
            .initialize_workspace(&handle, &initialize)
            .await
            .unwrap();

        let requests = backend.workspace_recovery_requests();
        let [(reopen_handle, HostedMutation::RestoreAndReopen(observed_reopen)), (initialize_handle, HostedMutation::InitializeWorkspace(observed_initialize))] =
            requests.as_slice()
        else {
            panic!("expected one reopen followed by one workspace initialization");
        };
        assert_eq!(reopen_handle, &handle);
        assert_eq!(initialize_handle, &handle);
        assert_eq!(observed_reopen, &reopen);
        assert_eq!(observed_initialize, &initialize);
    }

    #[tokio::test]
    async fn v4_hosted_removed_workspace_refuses_its_original_initialize_receipt() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let mut bootstrap = bootstrap_request(&receiver, "fixture-workspace-closure");
        let original = bootstrap.request.default_workspace.clone();
        bootstrap.request.default_workspace.workspace_id = "default-id".into();
        bootstrap.request.default_workspace.name = "default".into();
        adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        let mut initialize = envelope(
            &receiver,
            None,
            1,
            InitializeWorkspacePayload {
                rt_op_id: state::digest(b"fixture-closed-init"),
                workspace: original.clone(),
                setup: bootstrap.request.install,
            },
        );
        adapter
            .initialize_workspace(&handle, &initialize)
            .await
            .unwrap();
        let mut child = open_request(&receiver, "closed-child");
        adapter.open_agent_complete(&handle, &child).await.unwrap();
        let remove = envelope(
            &receiver,
            None,
            2,
            RemoveWorkspacePayload {
                rt_op_id: state::digest(b"fixture-closed-remove"),
                workspace_id: original.workspace_id,
                name: original.name,
                agent_slots: vec![child.request.resources.agent_id.clone()],
            },
        );
        let removed = adapter.remove_workspace(&handle, &remove).await.unwrap();
        initialize.authority_fence = 5;
        assert!(matches!(
            adapter.initialize_workspace(&handle, &initialize).await,
            Err(AdapterError::Rejected(_))
        ));
        child.authority_fence = 5;
        assert!(matches!(
            adapter.open_agent_complete(&handle, &child).await,
            Err(AdapterError::Rejected(_))
        ));
        assert_eq!(
            adapter.remove_workspace(&handle, &remove).await.unwrap(),
            removed
        );
        let after = backend.snapshot(&handle).await.unwrap();
        assert!(!after.workspaces.contains_key("main"));
        assert!(after.agents.is_empty());
    }

    #[tokio::test]
    async fn v4_hosted_workspace_replay_cannot_remove_a_replacement_lineage() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let original = bootstrap_request(&receiver, "fixture-workspace-original");
        adapter.bootstrap_runtime(&handle, &original).await.unwrap();
        let (agent, _) = open(&adapter, &handle, &receiver, "child").await;
        let mut remove = envelope(
            &receiver,
            None,
            2,
            RemoveWorkspacePayload {
                rt_op_id: state::digest(b"fixture-workspace-remove"),
                workspace_id: original.request.default_workspace.workspace_id.clone(),
                name: original.request.default_workspace.name.clone(),
                agent_slots: vec![agent.agent_id],
            },
        );
        let removed = adapter.remove_workspace(&handle, &remove).await.unwrap();
        let snapshot = backend.snapshot(&handle).await.unwrap();
        assert!(snapshot.workspaces.is_empty());
        assert!(snapshot.agents.is_empty());
        assert!(snapshot.worktrees.is_empty());
        assert!(snapshot.homes.is_empty());

        let mut replacement = original.request.default_workspace;
        replacement.workspace_id = "replacement-workspace-id".into();
        let setup = CommandPlan {
            commands: vec![],
            ..original.request.install
        };
        let added = adapter
            .initialize_workspace(
                &handle,
                &envelope(
                    &receiver,
                    None,
                    1,
                    InitializeWorkspacePayload {
                        rt_op_id: state::digest(b"fixture-workspace-recreate"),
                        workspace: replacement.clone(),
                        setup,
                    },
                ),
            )
            .await
            .unwrap();

        remove.authority_fence += 1;
        assert_eq!(
            adapter
                .remove_workspace(&handle, &remove)
                .await
                .unwrap()
                .receipt,
            removed.receipt
        );
        remove.authority_fence += 1;
        remove.provenance.as_mut().unwrap().originating_fence = remove.authority_fence;
        remove.request.rt_op_id = state::digest(b"fixture-workspace-delayed");
        assert!(matches!(
            adapter.remove_workspace(&handle, &remove).await,
            Err(AdapterError::OperationIdentityConflict(_))
        ));
        assert_eq!(
            backend.snapshot(&handle).await.unwrap().workspaces,
            BTreeMap::from([(replacement.name.clone(), added.receipt.workspace)])
        );
    }
}
