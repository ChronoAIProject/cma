//! Stable runtime request identities survive transfer to the owned hierarchy.

use crate::sandbox::worker::fenced_timeout::{OperationContext, OperationResource};
use cma_sandbox_ops::worker::prepared_create_rules::{
    prepared_adoption, prepared_create_receipt, prepared_runtime, prepared_session_authority,
    prepared_workspace_receipt, PreparedAdoption, PreparedReceipt, PreparedRuntime,
    PreparedWorkspaceIdentity, PreparedWorkspaceReceipt,
};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxStatus, WarmSandbox, WarmSandboxState};
use layer3_adapter::codex::{render_agent_home, render_launch, CodexConfig};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, CredentialPlan, MutationProvenance,
    PrepareAgentResourcesPayload, PrepareAgentResourcesRequest, PrepareAgentResourcesResponse,
    RuntimeIdentity, WorktreeTarget,
};
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest, OpenAgentCompletePayload,
    OpenAgentCompleteRequest, WorkspacePlan,
};
use layer3_adapter::{AgentHomeRequest, AgentOpenRequest};
use layer3_adapter::{
    AgentSlot, ConversationId, PreparedAgentStatusRequest, RuntimeHandle, SandboxAdapter,
    WorkspaceSource,
};

use super::rejected;

pub(in crate::sandbox) fn verify_prepared_create_receipt(
    request: &PrepareAgentResourcesRequest,
    response: &PrepareAgentResourcesResponse,
    retained_branch: &str,
) -> layer3_adapter::Result<()> {
    let expected = &request.request.resources;
    let actual = &response.receipt.resources;
    // Adoption retains the Worktree created during pool preparation.
    let path = format!(
        "/home/cma/{}/.worktrees/{}",
        expected.worktree.workspace, expected.worktree.name
    );
    let home = format!("/home/cma/.cma/agents/{}/home", expected.agent_id.as_str());
    if !prepared_create_receipt(PreparedReceipt {
        fence: response.authority_fence,
        expected_fence: request.authority_fence,
        operation: &response.receipt.rt_op_id,
        expected_operation: &request.request.rt_op_id,
        agent_matches: actual.agent_id == expected.agent_id,
        commit: &actual.base_commit,
        expected_commit: &expected.base,
        worktree: &actual.worktree_path,
        expected_worktree: &path,
        branch: &actual.branch,
        expected_branch: retained_branch,
        home: &actual.home,
        expected_home: &home,
        conversation_matches: response.receipt.conversation_id == request.request.conversation_id,
        output_present: !response.receipt.output_stream_id.is_nil(),
    }) {
        return Err(rejected(
            "prepared receipt does not match the admitted Agent resources",
        ));
    }
    Ok(())
}

pub(in crate::sandbox) fn prepared_create_request(
    parent: &Sandbox,
    prepared: &WarmSandbox,
    ctx: &OperationContext,
    credential: CredentialPlan,
) -> layer3_adapter::Result<PrepareAgentResourcesRequest> {
    let invalid = || rejected("prepared adoption requires the admitted hierarchy and runtime");
    if !prepared_adoption(PreparedAdoption {
        prepared_claim_execution: ctx.resource == OperationResource::Sandbox
            && ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox
            && ctx.lease.phase == OpExecPhase::Executing,
        provisioning: parent.status == SandboxStatus::Provisioning,
        claimed: prepared.state == WarmSandboxState::Claimed,
        sandbox: parent.id.as_str(),
        target: ctx.sandbox_id.as_str(),
        reservation: prepared.id.as_str(),
        home_matches: prepared.home == parent.lifecycle.home,
        installed: prepared.installed_request_sha256.as_deref(),
        admitted_installation: parent.work.prepared_installation_digest.as_deref(),
        credential_generation: credential.custody_generation,
    }) {
        return Err(invalid());
    }
    super::validate_plan(prepared)?;
    let [workspace] = prepared.workspaces.as_slice() else {
        return Err(invalid());
    };
    let [agent] = workspace.agents.as_slice() else {
        return Err(invalid());
    };
    let conversation = agent.conversation_id.as_ref().ok_or_else(invalid)?;
    let runtime = parent.runtime.as_ref().ok_or_else(invalid)?;
    let retained = prepared.runtime.as_ref().ok_or_else(invalid)?;
    if !prepared_runtime(PreparedRuntime {
        workspace_ready: workspace.is_ready(),
        generation: runtime.provision_generation,
        retained_generation: retained.provision_generation,
        admitted_generation: ctx.runtime_generation,
        runtime_matches: runtime.runtime_id == retained.runtime_id,
        version_matches: runtime.runtime_version == retained.runtime_version,
        boot_matches: runtime.boot_id == retained.boot_id,
    }) {
        return Err(invalid());
    }
    let boot_id = runtime
        .boot_id
        .clone()
        .filter(|_| runtime.valid_boot_id())
        .ok_or_else(invalid)?;
    let home = prepared
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(invalid)?;
    let op_id = ctx
        .keys()
        .supervisor_operation_key("prepare_agent_resources")
        .to_string();
    let (resources, launch) = prepared_resources(prepared, &op_id)?;
    Ok(PrepareAgentResourcesRequest::new_v4(
        ctx.lease.op_fence,
        PrepareAgentResourcesPayload {
            rt_op_id: op_id,
            credential,
            resources,
            conversation_id: layer3_adapter::ConversationId::new(conversation.as_str()),
            launch,
        },
        MutationProvenance {
            originating_fence: ctx.lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: parent.id.to_string(),
                generation: ctx.runtime_generation,
                home_identity: home.identity()?,
                boot_id,
            },
            workspace_id: Some(workspace.id.to_string()),
        },
    ))
}

fn prepared_resources(
    prepared: &WarmSandbox,
    operation: &str,
) -> layer3_adapter::Result<(AgentResourcePlan, AgentProcessPlan)> {
    let workspace = &prepared.workspaces[0];
    let agent = &workspace.agents[0];
    let profile = &prepared.plan.workspaces[0].agents[0].content;
    let options = super::super::runtime_mapping::profile_runtime_options(
        profile,
        &prepared.plan.profile.content,
        &agent.id,
        "/home/cma/workspace/.worktrees/wt-1",
    );
    let home = render_agent_home(
        &AgentHomeRequest::new(
            operation,
            options.clone(),
            profile.system_prompt.clone(),
            vec![],
        ),
        &CodexConfig::default(),
    )?;
    let process = render_launch(&AgentOpenRequest::new(operation, options, None))?;
    Ok((
        AgentResourcePlan {
            agent_id: home.agent_id,
            worktree: WorktreeTarget {
                workspace: "workspace".into(),
                name: "wt-1".into(),
            },
            base: workspace
                .resolved_commit
                .clone()
                .ok_or_else(|| rejected("prepared workspace base is missing"))?,
            files: home.files,
            symlinks: home.symlinks,
            skills: home.skills,
        },
        AgentProcessPlan {
            program: process.program,
            args: process.args,
            env: process.env,
        },
    ))
}

fn open_operation(sandbox: &str, operation: &str, fence: u64) -> String {
    DeterministicKeyTree::new(sandbox, operation, fence)
        .supervisor_operation_key("open_agent_complete")
        .to_string()
}

pub(crate) fn prepared_worktree_branch(sandbox: &str) -> String {
    let operation = open_operation(sandbox, &format!("native-preparation:{sandbox}"), 1);
    format!("cma/wt-1-{operation}")
}

async fn open_prepared_agent(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
    handle: &RuntimeHandle,
    authority: super::PreparationAuthority<'_>,
) -> layer3_adapter::Result<String> {
    let operation = open_operation(
        record.id.as_str(),
        authority.operation_id,
        authority.originating_fence,
    );
    let (resources, launch) = prepared_resources(record, &operation)?;
    let request = OpenAgentCompleteRequest::new_v4(
        authority.write_fence,
        OpenAgentCompletePayload {
            rt_op_id: operation,
            resources,
            launch,
        },
        MutationProvenance {
            originating_fence: authority.originating_fence,
            runtime: super::prepared_runtime_identity(record)?,
            workspace_id: Some(record.workspaces[0].id.to_string()),
        },
    );
    let response = adapter.open_agent_complete(handle, &request).await?;
    let resources = &response.receipt.resources;
    let expected = &request.request.resources;
    if response.authority_fence != request.authority_fence
        || response.receipt.rt_op_id != request.request.rt_op_id
        || resources.agent_id != expected.agent_id
        || resources.base_commit != expected.base
        || resources.worktree_path != "/home/cma/workspace/.worktrees/wt-1"
        || resources.branch != prepared_worktree_branch(record.id.as_str())
        || resources.home != format!("/home/cma/.cma/agents/{}/home", expected.agent_id.as_str())
        || response.receipt.conversation_id.to_string().is_empty()
    {
        return Err(rejected("prepared open returned another Agent hierarchy"));
    }
    Ok(response.receipt.conversation_id.to_string())
}

pub(super) async fn prepare_step(
    adapter: &dyn SandboxAdapter,
    record: &mut WarmSandbox,
    handle: &RuntimeHandle,
    authority: super::PreparationAuthority<'_>,
    proof: &mut Option<super::NativePreparedWorkspaceProof>,
) -> layer3_adapter::Result<()> {
    if !record.workspaces[0].setup_ready {
        let execution = record.plan.execution;
        let keys = DeterministicKeyTree::new(
            record.id.as_str(),
            authority.operation_id,
            authority.originating_fence,
        );
        let request = InitializeWorkspaceRequest::new_v4(
            authority.write_fence,
            InitializeWorkspacePayload {
                rt_op_id: keys
                    .supervisor_operation_key("initialize-workspace")
                    .to_string(),
                workspace: WorkspacePlan {
                    workspace_id: record.workspaces[0].id.to_string(),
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
            MutationProvenance {
                originating_fence: authority.originating_fence,
                runtime: super::prepared_runtime_identity(record)?,
                workspace_id: None,
            },
        );
        let response = adapter.initialize_workspace(handle, &request).await?;
        let checkout = &response.receipt.workspace;
        if !prepared_workspace_receipt(PreparedWorkspaceReceipt {
            expected: PreparedWorkspaceIdentity {
                fence: request.authority_fence,
                operation: &request.request.rt_op_id,
                workspace: &request.request.workspace.workspace_id,
                name: &request.request.workspace.name,
            },
            observed: PreparedWorkspaceIdentity {
                fence: response.authority_fence,
                operation: &response.receipt.rt_op_id,
                workspace: &checkout.workspace_id,
                name: &checkout.name,
            },
            path: &checkout.path,
            commit: checkout.resolved_commit.as_bytes(),
            retained_commit: record.workspaces[0]
                .resolved_commit
                .as_deref()
                .map(str::as_bytes),
            source_commit: checkout.source_commit.as_deref(),
            setup_count: response.receipt.setup_commands.len(),
        }) {
            return Err(rejected("prepared Workspace initialization proof changed"));
        }
        record.workspaces[0].resolved_commit = Some(checkout.resolved_commit.clone());
        record.workspaces[0].setup_ready = true;
        *proof = Some(
            super::NativePreparedWorkspaceProof::initialized(record, &request, response)
                .map_err(|error| rejected(&error.to_string()))?,
        );
        return Ok(());
    }
    let workspace = &mut record.workspaces[0];
    let agent = &mut workspace.agents[0];
    if agent.skills.is_none() {
        agent.skills = Some(Vec::new());
        return Ok(());
    }
    if agent.conversation_id.is_none() {
        let conversation = open_prepared_agent(adapter, record, handle, authority).await?;
        record.workspaces[0].agents[0].conversation_id = Some(conversation);
        return Ok(());
    }
    if workspace.is_ready() {
        record.state = WarmSandboxState::Ready;
    }
    Ok(())
}

pub(super) async fn verify_session(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
    handle: &RuntimeHandle,
    authority: super::PreparationAuthority<'_>,
) -> layer3_adapter::Result<()> {
    if !prepared_session_authority(
        authority.operation_id,
        authority.originating_fence,
        authority.write_fence,
    ) {
        return Err(rejected(
            "prepared session verification requires exact admitted authority",
        ));
    }
    let workspace = &record.workspaces[0];
    let agent = &workspace.agents[0];
    let conversation = agent
        .conversation_id
        .as_deref()
        .ok_or_else(|| rejected("prepared conversation missing"))?;
    let runtime = super::prepared_runtime_identity(record)?;
    let request = PreparedAgentStatusRequest {
        sandbox_id: runtime.sandbox_id,
        generation: runtime.generation,
        home_identity: runtime.home_identity,
        boot_id: runtime.boot_id,
        workspace_id: workspace.id.to_string(),
        slot: AgentSlot::new(agent.id.as_str()),
        open_rt_op_id: open_operation(
            record.id.as_str(),
            authority.operation_id,
            authority.originating_fence,
        ),
        conversation_id: ConversationId::new(conversation),
        authority_fence: authority.write_fence,
    };
    let status = adapter.prepared_agent_status(handle, &request).await?;
    status.validate_for(&request)?;
    Ok(())
}
