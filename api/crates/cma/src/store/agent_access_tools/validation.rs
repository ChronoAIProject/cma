use super::*;
use cma_access::startup_credential::{
    startup_credential_access, StartupCredentialAccess, StartupCredentialKey,
};
use crate::store::agent_tool_open::{live_start_fence, settled_initial_fence, valid_fence};
pub(super) use cma_access::agent_tool_authority::agent_tool_conversation_id as valid_conversation;
use cma_access::agent_tool_authority::{
    agent_tool_enrollment_fence, agent_tool_initial_candidate, agent_tool_lineage_current,
    agent_tool_runtime_current, agent_tool_worktree_access, AgentToolLineage, AgentToolWorktree,
};
use layer2_core::sandbox::store::AgentProvenanceSnapshot;
use layer2_core::sandbox::{Agent, SandboxCredentialAuthority};

pub(super) fn scope(snapshot: &AgentProvenanceSnapshot, runtime: &RuntimeHandle) -> Result<Scope> {
    open_scope(snapshot, runtime, None)
}

pub(super) fn open_scope(
    snapshot: &AgentProvenanceSnapshot,
    runtime: &RuntimeHandle,
    numbered_fence: Option<u64>,
) -> Result<Scope> {
    let lineage = &snapshot.resource.lineage;
    let agent = lineage.agent.as_ref().ok_or(Error::Refused)?;
    let tree = lineage.worktree.as_ref().ok_or(Error::Refused)?;
    let workspace = lineage.workspace.as_ref().ok_or(Error::Refused)?;
    let sandbox = &lineage.sandbox;
    let process = sandbox.runtime.as_ref().ok_or(Error::Refused)?;
    let creation = snapshot
        .creation_provenance(&agent.id)
        .map_err(|_| Error::Refused)?;
    let worktree = agent_tool_worktree_access(tree.status);
    let fence = if matches!(worktree, AgentToolWorktree::NeedsLiveStartFence) {
        live_start_fence(agent)
    } else {
        None
    };
    if !sandbox.credential.source.is_managed()
        || !agent_tool_lineage_current(AgentToolLineage {
            agent: &agent.id,
            attached_agent: tree.agent_id.as_ref(),
            agent_status: agent.status,
            stopped_at: agent.stopped_at.as_deref(),
            deleted_at: agent.deleted_at.as_deref(),
            stop_requested: agent.requested_stop_reason.is_some(),
            sandbox_status: sandbox.status,
            workspace_status: workspace.status,
            worktree,
            live_start_fence: fence,
        })
        || !agent_tool_runtime_current(
            &process.runtime_id,
            &runtime.0,
            process.provision_generation,
        )
    {
        return Err(Error::Refused);
    }
    let credential = &sandbox.credential;
    let current = credential.current.as_ref().map(credential_key);
    let pending = credential.pending.as_ref().map(credential_key);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs());
    let live_fence = if agent.ready_at.is_none() && agent.conversation.conversation_id.is_none() {
        live_start_fence(agent)
    } else {
        None
    };
    match startup_credential_access(
        credential.delivered,
        current,
        pending,
        credential.key_generation,
        now,
        numbered_fence,
        live_fence,
    ) {
        StartupCredentialAccess::Enroll => {}
        StartupCredentialAccess::Wait => return Err(Error::StartupCredentialRotationPending),
        StartupCredentialAccess::Refuse => return Err(Error::Refused),
    }
    Ok(Scope {
        creation,
        runtime: process.clone(),
    })
}

fn credential_key(authority: &SandboxCredentialAuthority) -> StartupCredentialKey<'_> {
    StartupCredentialKey {
        generation: authority.generation,
        provider_key_id: &authority.provider_key_id,
        expires_at: layer2_core::seconds_from_rfc3339(&authority.expires_at),
    }
}

pub(super) fn request(
    snapshot: &AgentProvenanceSnapshot,
    request: &AgentOpenRequest,
    fence: u64,
) -> Result<()> {
    request_identity(snapshot, request)?;
    let agent = snapshot
        .resource
        .lineage
        .agent
        .as_ref()
        .ok_or(Error::Refused)?;
    if !valid_fence(agent, request, fence) {
        return Err(Error::Refused);
    }
    Ok(())
}

/// A retained attachment outlives the lease that published it. Only maintenance
/// may use that exact completed lease; its durable operation is checked by the
/// caller. Any newly scheduled/claimed work or a later fence invalidates it.
pub(super) fn retained_request(
    snapshot: &AgentProvenanceSnapshot,
    request: &AgentOpenRequest,
    fence: u64,
) -> Result<()> {
    request_identity(snapshot, request)?;
    let agent = snapshot
        .resource
        .lineage
        .agent
        .as_ref()
        .ok_or(Error::Refused)?;
    if !valid_fence(agent, request, fence) && !settled_initial_fence(agent, fence) {
        return Err(Error::Refused);
    }
    Ok(())
}

fn request_identity(snapshot: &AgentProvenanceSnapshot, request: &AgentOpenRequest) -> Result<()> {
    if !crate::store::agent_tool_open::matches(&snapshot.resource.lineage, request) {
        return Err(Error::Refused);
    }
    Ok(())
}

// formal: blocked — Check initial enrollment before reading the live start fence. | std::time::SystemTime in live_start_fence | agent_tool_initial_candidate and agent_tool_enrollment_fence prove the pure checks. | store::agent_access_tools::tests::access_rollout_enrolls_only_initial_open_and_capability_parser_is_exact
pub(super) fn new_agent(agent: &Agent) -> bool {
    agent_tool_initial_candidate(
        agent.status,
        agent.ready_at.as_deref(),
        agent.conversation.conversation_id.as_deref(),
    ) && agent_tool_enrollment_fence(live_start_fence(agent))
}
