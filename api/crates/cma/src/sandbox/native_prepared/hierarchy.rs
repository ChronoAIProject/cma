//! Stable runtime request identities survive transfer to the owned hierarchy.

use layer2_core::sandbox::{WarmSandbox, WarmSandboxState};
use layer3_adapter::codex::{render_agent_home, render_launch, CodexConfig};
use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, CommandPlan, InitializeWorkspacePayload,
    InitializeWorkspaceRequest, OpenAgentCompletePayload, OpenAgentCompleteRequest, WorkspacePlan,
    WorktreeTarget,
};
use layer3_adapter::{
    AgentHomeRequest, AgentOpenRequest, ConversationChannel, RuntimeHandle, SandboxAdapter,
    WorkspaceSource,
};

use super::{rejected, NativePreparedWorkspaceProof, PreparationAuthority};

pub(super) async fn prepare_step(
    adapter: &dyn SandboxAdapter,
    record: &mut WarmSandbox,
    handle: &RuntimeHandle,
    proof: &mut Option<NativePreparedWorkspaceProof>,
    authority: PreparationAuthority<'_>,
) -> layer3_adapter::Result<()> {
    let workspace = &record.workspaces[0];
    if !workspace.setup_ready {
        let execution = record.plan.execution;
        let workspace_id = workspace.id.to_string();
        let request: InitializeWorkspaceRequest = authority.request(
            record,
            Some(workspace_id.clone()),
            InitializeWorkspacePayload {
                rt_op_id: authority.effect_key(record, "initialize_workspace"),
                workspace: WorkspacePlan {
                    workspace_id,
                    name: "workspace".into(),
                    source: WorkspaceSource::Init,
                    clone_depth: execution.clone_depth,
                    repository_connection_id: None,
                },
                setup: CommandPlan {
                    commands: Vec::new(),
                    timeout_seconds: execution.command_timeout_seconds,
                    total_timeout_seconds: execution.total_timeout_seconds,
                    output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
                },
            },
        )?;
        let response = adapter.initialize_workspace(handle, &request).await?;
        let commit = &response.receipt.workspace.resolved_commit;
        if workspace
            .resolved_commit
            .as_ref()
            .is_some_and(|previous| previous != commit)
        {
            return Err(rejected("prepared Workspace checkout changed"));
        }
        record.workspaces[0].resolved_commit = Some(commit.clone());
        record.workspaces[0].setup_ready = true;
        *proof = Some(
            NativePreparedWorkspaceProof::initialized(record, &request, response)
                .map_err(|error| rejected(&error.to_string()))?,
        );
        return Ok(());
    }

    let agent = &mut record.workspaces[0].agents[0];
    if agent.skills.is_none() {
        agent.skills = Some(Vec::new());
        return Ok(());
    }
    if agent.conversation_id.is_none() {
        let conversation = open_prepared_agent(adapter, record, handle, authority).await?;
        record.workspaces[0].agents[0].conversation_id = Some(conversation);
        return Ok(());
    }
    if record.workspaces[0].is_ready() {
        record.state = WarmSandboxState::Ready;
    }
    Ok(())
}

async fn open_prepared_agent(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
    handle: &RuntimeHandle,
    authority: PreparationAuthority<'_>,
) -> layer3_adapter::Result<String> {
    let workspace = &record.workspaces[0];
    let attach = attachment_request(record, authority);
    let profile = &record.plan.workspaces[0].agents[0].content;
    let home = render_agent_home(
        &AgentHomeRequest::new(
            attach.operation_id.clone(),
            attach.options.clone(),
            profile.system_prompt.clone(),
            Vec::new(),
        ),
        &CodexConfig::default(),
    )?;
    let launch = render_launch(&attach)?;
    let base = workspace
        .resolved_commit
        .clone()
        .ok_or_else(|| rejected("prepared Workspace commit missing"))?;
    let request: OpenAgentCompleteRequest = authority.request(
        record,
        Some(workspace.id.to_string()),
        OpenAgentCompletePayload {
            rt_op_id: attach.operation_id.clone(),
            resources: AgentResourcePlan {
                agent_id: home.agent_id,
                worktree: WorktreeTarget {
                    workspace: "workspace".into(),
                    name: "wt-1".into(),
                },
                base,
                files: home.files,
                symlinks: home.symlinks,
                skills: home.skills,
            },
            launch: AgentProcessPlan {
                program: launch.program,
                args: launch.args,
                env: launch.env,
            },
        },
    )?;
    let response = adapter.open_agent_complete(handle, &request).await?;
    let receipt = response.receipt;
    let conversation = receipt.conversation_id.0.to_string();
    if response.authority_fence != request.authority_fence
        || receipt.rt_op_id != request.request.rt_op_id
        || receipt.resources.agent_id != request.request.resources.agent_id
        || receipt.resources.base_commit != request.request.resources.base
        || receipt.resources.worktree_path != attach.options.working_directory
        || receipt.resources.home != attach.options.home_directory
        || conversation.is_empty()
        || conversation.len() > 512
        || conversation.trim() != conversation
        || conversation.chars().any(char::is_control)
    {
        return Err(rejected(
            "prepared Agent open receipt does not match its request",
        ));
    }
    let provenance = request.provenance.expect("prepared request is fenced");
    let identity = HostedAttachmentIdentity {
        runtime: handle.clone(),
        slot: receipt.resources.agent_id,
        authority_fence: response.authority_fence,
        boot_id: provenance.runtime.boot_id,
        rt_op_id: receipt.rt_op_id,
        conversation_id: receipt.conversation_id,
        stream_id: None,
    };
    let attach = attach_session(
        adapter,
        handle,
        authority.current_fence,
        &attach,
        &conversation,
    );
    check_conversation(
        with_hosted_attachment_identity(identity, attach).await?,
        &conversation,
    )?;
    Ok(conversation)
}

pub(super) async fn verify_session(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
    handle: &RuntimeHandle,
    authority: PreparationAuthority<'_>,
) -> layer3_adapter::Result<()> {
    let conversation = record.workspaces[0].agents[0]
        .conversation_id
        .as_deref()
        .ok_or_else(|| rejected("prepared conversation missing"))?;
    let request = attachment_request(record, authority);
    let opened = attach_session(
        adapter,
        handle,
        authority.current_fence,
        &request,
        conversation,
    )
    .await?;
    check_conversation(opened, conversation)
}

fn attachment_request(
    record: &WarmSandbox,
    authority: PreparationAuthority<'_>,
) -> AgentOpenRequest {
    let agent = &record.workspaces[0].agents[0];
    let options = super::super::runtime_mapping::profile_runtime_options(
        &record.plan.workspaces[0].agents[0].content,
        &record.plan.profile.content,
        &agent.id,
        "/home/cma/workspace/.worktrees/wt-1",
    );
    AgentOpenRequest::new(
        authority.effect_key(record, "open_agent_complete"),
        options,
        None,
    )
}

async fn attach_session(
    adapter: &dyn SandboxAdapter,
    handle: &RuntimeHandle,
    fence: u64,
    request: &AgentOpenRequest,
    conversation: &str,
) -> layer3_adapter::Result<ConversationChannel> {
    let (sender, mut receiver) = tokio::sync::mpsc::channel(256);
    let mut drain = tokio::task::JoinSet::new();
    drain.spawn(async move { while receiver.recv().await.is_some() {} });
    let result = adapter
        .reconnect_agent(handle, fence, request, conversation, sender)
        .await;
    drain.shutdown().await;
    result
}

fn check_conversation(
    channel: ConversationChannel,
    conversation: &str,
) -> layer3_adapter::Result<()> {
    if channel.conversation_id.as_deref() == Some(conversation) {
        Ok(())
    } else {
        Err(rejected("prepared conversation identity changed"))
    }
}
