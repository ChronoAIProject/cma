//! Prepare stable workspace, worktree, home and idle conversation identities before claim.

use layer2_core::profiles::WorkspaceLocation;
use layer2_core::sandbox::{WarmSandbox, WarmSandboxState};
use layer2_core::SubjectId;
use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest, MutationProvenance,
    OpenAgentCompleteRequest, WorkspacePlan, WorktreeTarget,
};
use layer3_adapter::{
    AgentHomeRequest, AgentOpenRequest, RuntimeHandle, SandboxAdapter, WorkspaceSource,
};

use crate::sandbox::agent_skills::AgentSkillResolver;
use crate::sandbox::runtime_mapping::profile_runtime_options;

pub(in crate::sandbox) async fn prepare_step(
    adapter: &dyn SandboxAdapter,
    skills: &dyn AgentSkillResolver,
    owner: &SubjectId,
    record: &mut WarmSandbox,
) -> layer3_adapter::Result<()> {
    let handle = RuntimeHandle::new(
        &record
            .runtime
            .as_ref()
            .ok_or_else(|| invalid("warm runtime is missing"))?
            .runtime_id,
    );
    let execution = record.plan.execution;
    let runtime = super::preparation::runtime_identity(record)?;
    let scope = record.id.clone();
    let effect_key = |action: &str| super::preparation::effect_key(&scope, action);
    for (workspace, plan) in record.workspaces.iter_mut().zip(&record.plan.workspaces) {
        let name = plan
            .profile
            .content
            .workspace_name()
            .map_err(|_| invalid("invalid warm workspace name"))?;
        if !workspace.setup_ready {
            let source = match &plan.profile.content.location {
                WorkspaceLocation::RepositorySnapshot { .. }
                | WorkspaceLocation::PublicRepositorySnapshot { .. } => {
                    return Err(invalid(
                        "repository snapshots require owner credentials after admission",
                    ))
                }
                WorkspaceLocation::GitRepository { url, reference } => WorkspaceSource::Clone {
                    url: url.clone(),
                    reference: reference.clone(),
                },
                WorkspaceLocation::Directory { .. } => WorkspaceSource::Init,
            };
            let workspace_id = workspace.id.to_string();
            let request = InitializeWorkspaceRequest::new_v4(
                1,
                InitializeWorkspacePayload {
                    rt_op_id: effect_key(&format!("initialize-workspace:{workspace_id}")),
                    workspace: WorkspacePlan {
                        workspace_id: workspace_id.clone(),
                        name,
                        source,
                        clone_depth: execution.clone_depth,
                        repository_connection_id: None,
                    },
                    setup: CommandPlan {
                        commands: plan.profile.content.preparation_commands(),
                        timeout_seconds: execution.command_timeout_seconds,
                        total_timeout_seconds: execution.total_timeout_seconds,
                        output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
                    },
                },
                MutationProvenance {
                    originating_fence: 1,
                    runtime: runtime.clone(),
                    workspace_id: Some(workspace_id),
                },
            );
            let response = adapter.initialize_workspace(&handle, &request).await?;
            let receipt = response.receipt;
            if response.authority_fence != request.authority_fence
                || receipt.rt_op_id != request.request.rt_op_id
                || receipt.workspace.workspace_id != request.request.workspace.workspace_id
                || receipt.workspace.name != request.request.workspace.name
                || receipt.setup_commands.len() != request.request.setup.commands.len()
                || receipt
                    .setup_commands
                    .iter()
                    .enumerate()
                    .any(|(index, command)| {
                        command.index as usize != index || command.exit_code != 0
                    })
                || workspace
                    .resolved_commit
                    .as_ref()
                    .is_some_and(|commit| commit != &receipt.workspace.resolved_commit)
            {
                return Err(invalid(
                    "warm workspace receipt changed the prepared identity",
                ));
            }
            workspace.resolved_commit = Some(receipt.workspace.resolved_commit);
            workspace.setup_ready = true;
            return Ok(());
        }
        for (index, (agent, profile)) in workspace.agents.iter_mut().zip(&plan.agents).enumerate() {
            if agent.conversation_id.is_some() {
                continue;
            }
            if agent.skills.is_none() {
                agent.skills = Some(
                    skills
                        .resolve_warm(owner, &profile.content.skills)
                        .await
                        .map_err(|_| invalid("public skill preparation failed"))?,
                );
                return Ok(());
            }
            let worktree = format!("wt-{}", index + 1);
            let material = agent.skills.as_ref().expect("persisted skill selection");
            for archive in skills
                .warm_archives(owner, material)
                .await
                .map_err(|_| invalid("public skill archive preparation failed"))?
            {
                adapter.cache_skill_archive(&handle, &archive).await?;
            }
            let options = profile_runtime_options(
                &profile.content,
                &record.plan.profile.content,
                &agent.id,
                &format!("/home/cma/{name}/.worktrees/{worktree}"),
            );
            let request = AgentHomeRequest::new(
                effect_key(&format!("open-agent-complete:{}", agent.id)),
                options.clone(),
                profile.content.system_prompt.clone(),
                skills
                    .runtime_skills(material)
                    .map_err(|_| invalid("public skill references are invalid"))?,
            );
            let payload = render_open_agent_plan(
                &request,
                WorktreeTarget {
                    workspace: name.clone(),
                    name: worktree,
                },
                workspace
                    .resolved_commit
                    .clone()
                    .expect("prepared workspace"),
                &CodexConfig::default(),
            )?;
            let request = OpenAgentCompleteRequest::new_v4(
                1,
                payload,
                MutationProvenance {
                    originating_fence: 1,
                    runtime: runtime.clone(),
                    workspace_id: Some(workspace.id.to_string()),
                },
            );
            let response = adapter.open_agent_complete(&handle, &request).await?;
            let receipt = response.receipt;
            if response.authority_fence != request.authority_fence
                || receipt.rt_op_id != request.request.rt_op_id
                || receipt.resources.agent_id != options.slot
                || receipt.resources.base_commit != request.request.resources.base
                || receipt.resources.worktree_path != options.working_directory
                || receipt.resources.home != options.home_directory
            {
                return Err(invalid("warm Agent receipt changed the prepared identity"));
            }
            agent.conversation_id = Some(receipt.conversation_id.0.to_string());
            return Ok(());
        }
    }
    if record
        .workspaces
        .iter()
        .all(|workspace| workspace.is_ready())
    {
        record.state = WarmSandboxState::Ready;
    }
    Ok(())
}

fn invalid(message: &str) -> layer3_adapter::AdapterError {
    layer3_adapter::AdapterError::Rejected(message.into())
}

/// Replaying the exact open and session identity proves the idle process still lives.
/// A missing process/session fails this check; it must never create a replacement.
pub(super) async fn verify_sessions(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
) -> layer3_adapter::Result<()> {
    let handle = RuntimeHandle::new(
        &record
            .runtime
            .as_ref()
            .ok_or_else(|| invalid("warm runtime is missing"))?
            .runtime_id,
    );
    for (workspace, plan) in record.workspaces.iter().zip(&record.plan.workspaces) {
        let name = plan
            .profile
            .content
            .workspace_name()
            .map_err(|_| invalid("invalid warm workspace name"))?;
        for (index, (agent, profile)) in workspace.agents.iter().zip(&plan.agents).enumerate() {
            let conversation = agent
                .conversation_id
                .as_deref()
                .ok_or_else(|| invalid("warm Agent conversation is missing"))?;
            let options = profile_runtime_options(
                &profile.content,
                &record.plan.profile.content,
                &agent.id,
                &format!("/home/cma/{name}/.worktrees/wt-{}", index + 1),
            );
            let request = AgentOpenRequest::new(
                super::preparation::effect_key(
                    &record.id,
                    &format!("open-agent-complete:{}", agent.id),
                ),
                options,
                None,
            );
            let (sender, mut receiver) = tokio::sync::mpsc::channel(256);
            let drain = tokio::spawn(async move { while receiver.recv().await.is_some() {} });
            let result = adapter
                .reconnect_agent(&handle, 1, &request, conversation, sender)
                .await;
            drain.abort();
            if result?.conversation_id.as_deref() != Some(conversation) {
                return Err(invalid("warm Agent conversation changed"));
            }
        }
    }
    Ok(())
}
