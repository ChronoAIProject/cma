use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest,
    InitializeWorkspaceResponse, MutationProvenance, RuntimeIdentity, WorkspacePlan,
};

/// Build the same immutable initialize body after an acknowledgment is lost.
#[allow(dead_code, reason = "fenced initialize adapter handoff")]
pub(super) fn initialize_request(
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
) -> Result<InitializeWorkspaceRequest, SandboxStoreError> {
    if parent.id != workspace.sandbox_id
        || parent.owner != workspace.owner
        || parent.status != SandboxStatus::Active
        || workspace.status != WorkspaceStatus::Preparing
        || lease.op_kind != MajorOpKind::CreateWorkspace
    {
        return Err(SandboxStoreError::Conflict);
    }
    let runtime = parent
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let generation = runtime
        .provision_generation
        .filter(|generation| *generation == parent.lifecycle.runtime_generation_high_water)
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let boot_id = runtime
        .boot_id
        .clone()
        .filter(|boot| !boot.is_empty())
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let home_identity = parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::SandboxNotReady)?
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let source = workspace.original_prepare_request()?;
    let execution = workspace
        .work
        .execution
        .ok_or(SandboxStoreError::Conflict)?;
    let profile = &workspace.profile.content;
    let mut commands = profile.preparation_commands();
    commands.extend(profile.credential_commands());
    let budget = lease.op_kind.hard_deadline().as_secs();
    let payload = InitializeWorkspacePayload {
        rt_op_id: lease
            .effect_keys(workspace.id.as_str())
            .supervisor_operation_key("initialize-workspace")
            .to_string(),
        workspace: WorkspacePlan {
            workspace_id: workspace.id.to_string(),
            name: workspace.name.clone(),
            source: source.source,
            clone_depth: source.clone_depth,
            repository_connection_id: source.repository_connection_id,
        },
        setup: CommandPlan {
            commands,
            timeout_seconds: execution.command_timeout_seconds.min(budget),
            total_timeout_seconds: execution.total_timeout_seconds.min(budget),
            output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
        },
    };
    Ok(InitializeWorkspaceRequest::new_v4(
        lease.op_fence,
        payload,
        MutationProvenance {
            // Creation admits a new Workspace identity with fence one.
            originating_fence: 1,
            runtime: RuntimeIdentity {
                sandbox_id: parent.id.to_string(),
                generation,
                home_identity,
                boot_id,
            },
            workspace_id: Some(workspace.id.to_string()),
        },
    ))
}

#[allow(dead_code, reason = "fenced initialize adapter handoff")]
pub(super) fn initialized_workspace(
    mut workspace: Workspace,
    request: &InitializeWorkspaceRequest,
    reply: InitializeWorkspaceResponse,
) -> Result<Workspace, SandboxStoreError> {
    let prepared = reply.receipt.workspace;
    let plan = &request.request.workspace;
    let commit_sha = |value: &str| {
        matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    let output_sha =
        |value: &str| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
    let source_matches = match &plan.source {
        RuntimeWorkspaceSource::RepositorySnapshot { reference, .. } => {
            prepared.source_commit.as_deref().is_some_and(commit_sha)
                && (plan.repository_connection_id.is_none() || &prepared.source_commit == reference)
        }
        RuntimeWorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
            prepared.source_commit.as_ref() == Some(commit)
        }
        _ => prepared.source_commit.is_none(),
    };
    if reply.authority_fence != request.authority_fence
        || reply.receipt.rt_op_id != request.request.rt_op_id
        || prepared.workspace_id != plan.workspace_id
        || prepared.workspace_id != workspace.id.as_str()
        || prepared.name != plan.name
        || prepared.name != workspace.name
        || prepared.path != workspace.path
        || !source_matches
        || reply.receipt.setup_commands.len() != request.request.setup.commands.len()
        || !reply
            .receipt
            .setup_commands
            .iter()
            .enumerate()
            .all(|(index, command)| {
                command.index as usize == index
                    && command.exit_code == 0
                    && output_sha(&command.stdout_sha256)
                    && output_sha(&command.stderr_sha256)
            })
    {
        return Err(SandboxStoreError::Conflict);
    }
    if let WorkspaceSource::RepositorySnapshot { source_commit, .. }
    | WorkspaceSource::PublicRepositorySnapshot { source_commit, .. } = &mut workspace.source
    {
        *source_commit = prepared.source_commit;
    }
    workspace
        .record_resolved_commit(prepared.resolved_commit)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(workspace)
}

impl WorkspaceWorker {
    pub(super) async fn setup(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let workspace = self.pin_execution(workspace).await?;
        let (_, runtime) = match self.runtime(&workspace).await {
            Ok(value) => value,
            Err(failure) => return self.handle_failure(workspace, failure, now).await,
        };
        let execution = workspace
            .work
            .execution
            .expect("execution policy was persisted");
        let request = WorkspaceSetupRequest::with_timeouts(
            workspace.operation_id(WorkspaceWorkStep::Setup),
            workspace.id.to_string(),
            workspace.name.clone(),
            workspace.profile.content.preparation_commands(),
            execution.command_timeout_seconds,
            execution.total_timeout_seconds,
            layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
        );
        layer2_core::sandbox::store::WorkAuthority::current()?;
        match self
            .dependencies
            .adapter
            .run_workspace_setup(&runtime, &request)
            .await
        {
            Ok(receipt) if valid_setup_receipt(&request, &receipt) => {
                let commands = workspace.profile.content.credential_commands();
                if !commands.is_empty() {
                    let binding = WorkspaceSetupRequest::with_timeouts(
                        format!("workspace:{}:credential-setup:v1", workspace.id),
                        workspace.id.to_string(),
                        workspace.name.clone(),
                        commands,
                        execution.command_timeout_seconds,
                        execution.total_timeout_seconds,
                        layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
                    );
                    layer2_core::sandbox::store::WorkAuthority::current()?;
                    match self
                        .dependencies
                        .adapter
                        .run_workspace_setup(&runtime, &binding)
                        .await
                    {
                        Ok(receipt) if valid_setup_receipt(&binding, &receipt) => (),
                        Ok(_) => {
                            return self
                                .handle_failure(workspace, WorkerFailure::invalid_receipt(), now)
                                .await
                        }
                        Err(error) => {
                            return self.handle_failure(workspace, failure(error), now).await
                        }
                    }
                }
                self.mark_ready(workspace, now).await
            }
            Ok(_) => {
                self.handle_failure(workspace, WorkerFailure::invalid_receipt(), now)
                    .await
            }
            Err(error) => self.handle_failure(workspace, failure(error), now).await,
        }
    }
}
