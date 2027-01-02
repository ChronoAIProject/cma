//! Stable runtime request identities survive transfer to the owned hierarchy.

use crate::sandbox::worker::fenced_timeout::{OperationContext, OperationResource};
use cma_operation_runner::fenced_timeout::create_prepared_rules::{
    prepared_adoption_matches, prepared_only_child, prepared_resources_match,
    prepared_runtime_matches, PreparedAdoption, PreparedResources, PreparedWorkspace,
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

// formal: no decision — Render the already-pinned Worktree and Agent home paths.
fn prepared_resource_paths(expected: &AgentResourcePlan) -> (String, String) {
    (
        format!(
            "/home/cma/{}/.worktrees/{}",
            expected.worktree.workspace, expected.worktree.name
        ),
        format!("/home/cma/.cma/agents/{}/home", expected.agent_id.as_str()),
    )
}

pub(in crate::sandbox) fn verify_prepared_create_receipt(
    request: &PrepareAgentResourcesRequest,
    response: &PrepareAgentResourcesResponse,
    retained_branch: &str,
) -> layer3_adapter::Result<()> {
    let expected = &request.request.resources;
    let actual = &response.receipt.resources;
    let (path, home) = prepared_resource_paths(expected);
    if response.authority_fence != request.authority_fence
        || response.receipt.rt_op_id != request.request.rt_op_id
        || actual.agent_id != expected.agent_id
        || actual.base_commit != expected.base
        || actual.worktree_path != path
        || actual.branch != retained_branch
        || actual.home != home
        || response.receipt.conversation_id != request.request.conversation_id
        || response.receipt.output_stream_id.is_nil()
    {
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
    if ctx.resource != OperationResource::Sandbox
        || ctx.lease.op_kind != MajorOpKind::ClaimPreparedSandbox
        || ctx.lease.phase != OpExecPhase::Executing
        || parent.status != SandboxStatus::Provisioning
        || ctx.sandbox_id != parent.id
        || prepared.id != parent.id
        || prepared.state != WarmSandboxState::Claimed
        || prepared.home != parent.lifecycle.home
        || prepared.installed_request_sha256.is_none()
        || prepared.installed_request_sha256 != parent.work.prepared_installation_digest
        || credential.custody_generation != Some(1)
    {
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
    if !workspace.is_ready()
        || runtime.provision_generation != Some(ctx.runtime_generation)
        || runtime.runtime_id != retained.runtime_id
        || runtime.provision_generation != retained.provision_generation
        || runtime.runtime_version != retained.runtime_version
        || runtime.boot_id != retained.boot_id
    {
        return Err(invalid());
    }
    build_prepared_create_request(parent, prepared, ctx, credential, &workspace.id, conversation, runtime)
}

fn build_prepared_create_request(
    parent: &Sandbox,
    prepared: &WarmSandbox,
    ctx: &OperationContext,
    credential: CredentialPlan,
    workspace_id: &layer2_core::WorkspaceId,
    conversation: &str,
    runtime: &layer2_core::sandbox::RuntimeBinding,
) -> layer3_adapter::Result<PrepareAgentResourcesRequest> {
    let invalid = || rejected("prepared adoption requires the admitted hierarchy and runtime");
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
            conversation_id: layer3_adapter::ConversationId::new(conversation),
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
            workspace_id: Some(workspace_id.to_string()),
        },
    ))
}

// formal: blocked — Apply the Runner receipt decision to the exact original request and Prepare reply. | cross-crate receipt comparison | The caller returns the existing refusal when the checked rule rejects the receipt. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::native_prepared_guard_tests::prepared_startup_preserves_the_original_conversation_across_takeover
pub(in crate::sandbox) fn verify_prepared_create_receipt_engine(
    request: &PrepareAgentResourcesRequest,
    response: &PrepareAgentResourcesResponse,
    retained_branch: &str,
) -> layer3_adapter::Result<()> {
    let expected = &request.request.resources;
    let actual = &response.receipt.resources;
    let (path, home) = prepared_resource_paths(expected);
    if !prepared_resources_match(
        PreparedResources {
            fence: request.authority_fence,
            operation: &request.request.rt_op_id,
            agent: expected.agent_id.as_str(),
            conversation: request.request.conversation_id.0.as_ref(),
            commit: &expected.base,
            worktree: &path,
            branch: retained_branch,
            home: &home,
        },
        PreparedResources {
            fence: response.authority_fence,
            operation: &response.receipt.rt_op_id,
            agent: actual.agent_id.as_str(),
            conversation: response.receipt.conversation_id.0.as_ref(),
            commit: &actual.base_commit,
            worktree: &actual.worktree_path,
            branch: &actual.branch,
            home: &actual.home,
        },
        response.receipt.output_stream_id.as_u128(),
    ) {
        return Err(rejected(
            "prepared receipt does not match the admitted Agent resources",
        ));
    }
    Ok(())
}

pub(in crate::sandbox) fn prepared_create_request_engine(
    parent: &Sandbox,
    prepared: &WarmSandbox,
    ctx: &OperationContext,
    credential: CredentialPlan,
) -> layer3_adapter::Result<PrepareAgentResourcesRequest> {
    let invalid = || rejected("prepared adoption requires the admitted hierarchy and runtime");
    if !prepared_adoption_matches(PreparedAdoption {
        resource: &ctx.resource,
        kind: ctx.lease.op_kind,
        phase: ctx.lease.phase,
        status: parent.status,
        reservation_claimed: prepared.state == WarmSandboxState::Claimed,
        sandbox: parent.id.as_str(),
        target: ctx.sandbox_id.as_str(),
        reservation: prepared.id.as_str(),
        installed: prepared.installed_request_sha256.as_deref(),
        admitted_installation: parent.work.prepared_installation_digest.as_deref(),
        credential_generation: credential.custody_generation,
    }) || !layer2_core::sandbox::same_prepared_home(
        prepared.home.as_deref(),
        parent.lifecycle.home.as_deref(),
    )
    {
        return Err(invalid());
    }
    super::validate_plan(prepared)?;
    let workspace = prepared_only_child(&prepared.workspaces).ok_or_else(invalid)?;
    let agent = prepared_only_child(&workspace.agents).ok_or_else(invalid)?;
    let conversation = agent.conversation_id.as_ref().ok_or_else(invalid)?;
    let runtime = parent.runtime.as_ref().ok_or_else(invalid)?;
    let retained = prepared.runtime.as_ref().ok_or_else(invalid)?;
    if !prepared_runtime_matches(
        PreparedWorkspace {
            commit: workspace.resolved_commit.as_deref(),
            setup_ready: workspace.setup_ready,
            skills_present: agent.skills.is_some(),
            conversation: Some(conversation.as_str()),
        },
        ctx.runtime_generation,
        super::super::worker::native_create::prepared_binding(retained),
        super::super::worker::native_create::prepared_binding(runtime),
    ) {
        return Err(invalid());
    }
    build_prepared_create_request(parent, prepared, ctx, credential, &workspace.id, conversation, runtime)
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
        if response.authority_fence != request.authority_fence
            || response.receipt.rt_op_id != request.request.rt_op_id
            || checkout.workspace_id != request.request.workspace.workspace_id
            || checkout.name != request.request.workspace.name
            || checkout.path != "/home/cma/workspace"
            || !matches!(checkout.resolved_commit.len(), 40 | 64)
            || !checkout
                .resolved_commit
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
            || checkout.source_commit.is_some()
            || !response.receipt.setup_commands.is_empty()
            || record.workspaces[0]
                .resolved_commit
                .as_ref()
                .is_some_and(|existing| existing != &checkout.resolved_commit)
        {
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
    if authority.operation_id.is_empty()
        || authority.originating_fence == 0
        || authority.write_fence < authority.originating_fence
    {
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
