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

#[cfg(test)]
mod receipt_order_tests {
    use crate::hosted::{
        memory::lifecycle_tests::{bootstrap_request, credential, envelope, fixture, open_request},
        HostedMutation,
    };
    use crate::wire::v4::{
        InitializeWorkspacePayload, RestoreAndReopenBatchPayload, WorkspacePlan,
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
                rt_op_id: "d".repeat(64),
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
                rt_op_id: "e".repeat(64),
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
    async fn v4_hosted_receiver_observes_typed_workspace_and_open_readbacks() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let bootstrap = bootstrap_request(&receiver, "observed-lifecycle");
        adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        backend.record_receiver_observations();
        let mut workspace = bootstrap.request.default_workspace;
        workspace.name = "observed".into();
        workspace.workspace_id = "observed-workspace".into();
        let initialize = envelope(
            &receiver,
            None,
            1,
            InitializeWorkspacePayload {
                rt_op_id: "a".repeat(64),
                workspace,
                setup: bootstrap.request.install,
            },
        );
        backend
            .refuse_next_workspace_initialization("observed-workspace", "repository_ref_not_found");
        let refused = adapter
            .initialize_workspace(&handle, &initialize)
            .await
            .unwrap_err();
        let AdapterError::InitializeWorkspaceDiscarded(evidence) = &refused else {
            panic!("receiver must report the exact Workspace discard");
        };
        assert_eq!(evidence.rt_op_id, initialize.request.rt_op_id);
        assert_eq!(evidence.workspace_id, "observed-workspace");
        assert_eq!(evidence.name, "observed");
        assert_eq!(evidence.authority_fence, 1);
        assert_eq!(evidence.reason, "repository_ref_not_found");
        let mut replay = initialize.clone();
        replay.authority_fence = 2;
        assert!(matches!(
            adapter.initialize_workspace(&handle, &replay).await,
            Err(AdapterError::InitializeWorkspaceDiscarded(evidence)) if evidence.authority_fence == 2
        ));
        assert!(!backend
            .snapshot(&handle)
            .await
            .unwrap()
            .workspaces
            .contains_key("observed"));
        let mut replacement = initialize.clone();
        replacement.authority_fence = 3;
        replacement.provenance.as_mut().unwrap().originating_fence = 3;
        replacement.request.rt_op_id = "b".repeat(64);
        let initialized = adapter
            .initialize_workspace(&handle, &replacement)
            .await
            .unwrap();
        let mut invalid = initialize.clone();
        invalid.authority_fence = 3;
        invalid.request.setup.commands.push("fixture".into());
        let refusal = adapter.initialize_workspace(&handle, &invalid).await;
        assert!(matches!(
            refusal,
            Err(AdapterError::OperationIdentityConflict(_))
        ));
        let workspace_calls = backend.initialize_workspace_observations();
        assert_eq!(workspace_calls.len(), 4);
        assert_eq!(workspace_calls[0].request, initialize);
        assert_eq!(workspace_calls[0].response, Some(Err(refused)));
        assert_eq!(workspace_calls[2].response, Some(Ok(initialized)));
        assert_eq!(workspace_calls[3].request, invalid);
        assert!(matches!(
            workspace_calls[3].response,
            Some(Err(AdapterError::OperationIdentityConflict(_)))
        ));

        let mut opening = open_request(&receiver, "observed-slot");
        let opened = adapter
            .open_agent_complete(&handle, &opening)
            .await
            .unwrap();
        opening.authority_fence = 2;
        let replayed = adapter
            .open_agent_complete(&handle, &opening)
            .await
            .unwrap();
        let open_calls = backend.open_agent_complete_observations();
        assert_eq!(open_calls.len(), 2);
        assert_eq!(open_calls[0].handle, handle);
        assert_eq!(open_calls[0].response, Some(Ok(opened)));
        assert_eq!(open_calls[1].request, opening);
        assert_eq!(open_calls[1].response, Some(Ok(replayed)));
    }
}
