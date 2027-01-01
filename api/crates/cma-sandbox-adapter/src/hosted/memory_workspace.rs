
#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_workspace_binding {
    () => {
use std::collections::BTreeSet;

use super::process;
use super::state::{digest, require_credential, runtime_home, safe_identity, successful_commands};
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
    refuse_source: impl FnOnce() -> crate::Result<()>,
) -> crate::Result<InitializeWorkspaceReceipt> {
    if !cma_sandbox_adapter::memory_preparation::prepared_workspace_without_credential(
        &request.workspace.name,
        &request.workspace.source,
        request.workspace.repository_connection_id.is_some(),
        !request.setup.commands.is_empty(),
        runtime.installation_ready,
        runtime.prepared_install.is_some(),
    ) {
        require_credential(runtime)?;
    }
    super::bootstrap::validate_commands(&request.setup)?;
    let workspace = plan(runtime, &request.workspace)?;
    refuse_source()?;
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
    use cma_sandbox_adapter::memory_authority_policy::{workspace_removal_binding_matches, workspace_removal_lineage_matches, workspace_removal_purged_matches, workspace_removal_route, WorkspaceRemovalObservation::*, WorkspaceRemovalRoute::*};
    let decide = |observation| workspace_removal_route(&request.workspace_id, &request.name, observation);
    let mut route = decide(Unobserved);
    if route == ReadName {
        route = match runtime.workspaces.get(&request.name) {
            Some(workspace) => decide(Named(&workspace.workspace_id)),
            None => decide(OtherNamesUnobserved),
        };
    }
    if route == ReadOtherNames {
        let lineage = runtime.workspaces.values()
            .find(|workspace| workspace_removal_lineage_matches(&request.workspace_id, &workspace.workspace_id));
        route = decide(OtherName(lineage.map(|workspace| workspace.workspace_id.as_str())));
    }
    match route {
        InvalidIdentity => return Err(AdapterError::Rejected("invalid workspace removal identity".into())),
        ForeignLineage => return Err(AdapterError::OperationIdentityConflict("workspace name belongs to another lineage".into())),
        ForeignName => return Err(AdapterError::OperationIdentityConflict("workspace lineage belongs to another name".into())),
        Continue => {},
        ReadName | ReadOtherNames => unreachable!("workspace removal observation has been supplied"),
    }
    let slots: BTreeSet<_> = request.agent_slots.iter().collect();
    if slots.len() != request.agent_slots.len()
        || slots.iter().any(|slot| !safe_identity(slot.as_str()))
        || runtime.worktree_bindings.iter().any(|(slot, binding)| {
            !workspace_removal_binding_matches(&request.workspace_id, &binding.workspace_id, slots.contains(slot))
        })
        || slots.iter().any(|slot| {
            !runtime.worktree_bindings.contains_key(*slot)
                && !workspace_removal_purged_matches(&request.workspace_id, runtime.purged_slots.get(*slot).map(String::as_str))
        })
    {
        return Err(AdapterError::Rejected(
            "workspace removal has an invalid child set".into(),
        ));
    }
    for slot in slots {
        process::purge(runtime, slot, &request.workspace_id);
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
        state,
    };
    use crate::wire::v4::{
        CommandPlan, InitializeWorkspacePayload, RemoveWorkspacePayload,
        RestoreAndReopenBatchPayload, RetainedDirectoryTombstone, StopAgentPayload, WorkspacePlan,
    };
    use crate::{AdapterError, AgentSlot, SandboxAdapter};

    #[tokio::test]
    async fn v4_hosted_workspace_removal_checks_retained_and_purged_slot_lineage() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let bootstrap = bootstrap_request(&receiver, "child-lineage");
        adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        let opening = open_request(&receiver, "child-lineage");
        let child = adapter
            .open_agent_complete(&handle, &opening)
            .await
            .unwrap()
            .receipt
            .resources;
        let stop = envelope(
            &receiver,
            Some("workspace-id"),
            2,
            StopAgentPayload {
                rt_op_id: state::digest(b"stop-child-lineage"),
                slot: child.agent_id.clone(),
            },
        );
        adapter.stop_agent(&handle, &stop).await.unwrap();
        let restore = envelope(
            &receiver,
            None,
            4,
            RestoreAndReopenBatchPayload {
                rt_op_id: state::digest(b"tombstone-child-worktree"),
                credential: credential(),
                pending_dir_tombstones: vec![RetainedDirectoryTombstone {
                    home_identity: receiver.home_identity.clone(),
                    incarnation_id: opening.request.rt_op_id.clone(),
                    path: child.worktree_path,
                }],
                agents: vec![],
            },
        );
        adapter
            .restore_and_reopen_batch(&handle, &restore)
            .await
            .unwrap();
        let before = backend.snapshot(&handle).await.unwrap();
        assert!(before.worktrees.is_empty());
        assert!(before.homes.contains_key(&child.agent_id));
        let mut removal = envelope(
            &receiver,
            None,
            1,
            RemoveWorkspacePayload {
                rt_op_id: state::digest(b"remove-foreign-child"),
                workspace_id: "foreign-id".into(),
                name: "foreign".into(),
                agent_slots: vec![child.agent_id.clone()],
            },
        );
        assert!(adapter.remove_workspace(&handle, &removal).await.is_err());
        removal.request.rt_op_id = state::digest(b"remove-unknown-child");
        removal.authority_fence = 2;
        removal.provenance.as_mut().unwrap().originating_fence = 2;
        removal.request.agent_slots = vec![AgentSlot::new("unknown")];
        assert!(adapter.remove_workspace(&handle, &removal).await.is_err());
        removal.request.rt_op_id = state::digest(b"remove-omit-child");
        removal.request.workspace_id = "workspace-id".into();
        removal.request.name = "main".into();
        removal.request.agent_slots.clear();
        assert!(adapter.remove_workspace(&handle, &removal).await.is_err());
        assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
        let runtimes = backend.runtimes.lock().await;
        let runtime = &runtimes[&handle];
        assert!(runtime.restored_conversations.contains_key(&child.agent_id));
        assert!(!runtime.agents[&child.agent_id].running);
        assert!(!runtime
            .purged_slots
            .contains_key(&AgentSlot::new("unknown")));
        assert_eq!(
            runtime.worktree_bindings[&child.agent_id].workspace_id,
            "workspace-id"
        );
    }

    #[tokio::test]
    async fn v4_hosted_restore_tombstone_invalidates_the_original_workspace_receipt() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let bootstrap = bootstrap_request(&receiver, "workspace-tombstone");
        adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        let mut original = envelope(
            &receiver,
            None,
            1,
            InitializeWorkspacePayload {
                rt_op_id: state::digest(b"workspace-original"),
                workspace: WorkspacePlan {
                    workspace_id: "original".into(),
                    name: "reuse".into(),
                    ..bootstrap.request.default_workspace
                },
                setup: bootstrap.request.install,
            },
        );
        let published = adapter
            .initialize_workspace(&handle, &original)
            .await
            .unwrap();
        let mut child = open_request(&receiver, "retired-child");
        child.provenance.as_mut().unwrap().workspace_id = Some("original".into());
        child.request.resources.worktree.workspace = "reuse".into();
        let child = adapter
            .open_agent_complete(&handle, &child)
            .await
            .unwrap()
            .receipt;
        let stop = |workspace: &str, fence| {
            envelope(
                &receiver,
                Some(workspace),
                fence,
                StopAgentPayload {
                    rt_op_id: state::digest(&fence.to_be_bytes()),
                    slot: child.resources.agent_id.clone(),
                },
            )
        };
        adapter
            .stop_agent(&handle, &stop("original", 2))
            .await
            .unwrap();
        let retirement = envelope(
            &receiver,
            None,
            4,
            RestoreAndReopenBatchPayload {
                rt_op_id: state::digest(b"workspace-retirement"),
                credential: credential(),
                pending_dir_tombstones: vec![RetainedDirectoryTombstone {
                    home_identity: receiver.home_identity.clone(),
                    incarnation_id: "original".into(),
                    path: published.receipt.workspace.path,
                }],
                agents: vec![],
            },
        );
        let retired = adapter
            .restore_and_reopen_batch(&handle, &retirement)
            .await
            .unwrap();
        original.authority_fence = 7;
        assert!(adapter
            .initialize_workspace(&handle, &original)
            .await
            .is_err());
        let mut successor = original.clone();
        successor.provenance.as_mut().unwrap().originating_fence = 7;
        successor.request.rt_op_id = state::digest(b"workspace-successor");
        successor.request.workspace.workspace_id = "successor".into();
        let successor = adapter
            .initialize_workspace(&handle, &successor)
            .await
            .unwrap();
        assert!(adapter
            .initialize_workspace(&handle, &original)
            .await
            .is_err());
        assert!(adapter
            .stop_agent(&handle, &stop("successor", 3))
            .await
            .is_err());
        let foreign_child = envelope(
            &receiver,
            None,
            8,
            RemoveWorkspacePayload {
                rt_op_id: state::digest(b"remove-successor-with-foreign-child"),
                workspace_id: "successor".into(),
                name: "reuse".into(),
                agent_slots: vec![child.resources.agent_id.clone()],
            },
        );
        assert!(adapter
            .remove_workspace(&handle, &foreign_child)
            .await
            .is_err());
        let retained = backend.runtimes.lock().await;
        let runtime = &retained[&handle];
        assert!(runtime.homes.contains_key(&child.resources.agent_id));
        assert_eq!(
            runtime
                .restored_conversations
                .get(&child.resources.agent_id),
            Some(&child.conversation_id)
        );
        drop(retained);
        assert_eq!(
            adapter
                .restore_and_reopen_batch(&handle, &retirement)
                .await
                .unwrap(),
            retired
        );
        assert_eq!(
            backend.snapshot(&handle).await.unwrap().workspaces["reuse"],
            successor.receipt.workspace
        );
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
    };
}
