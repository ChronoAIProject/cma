use super::*;
use crate::store::agent_tool_open::{live_start_fence, settled_initial_fence, valid_fence};
use cma_access::agent_tool_authority::{
    agent_tool_enrollment_fence, agent_tool_initial_candidate, agent_tool_lineage_current,
    agent_tool_runtime_current, agent_tool_worktree_access, AgentToolLineage, AgentToolWorktree,
};
use layer2_core::sandbox::store::AgentProvenanceSnapshot;
use layer2_core::sandbox::Agent;

pub(super) fn scope(snapshot: &AgentProvenanceSnapshot, runtime: &RuntimeHandle) -> Result<Scope> {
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
        || !sandbox.credential.delivered
        || sandbox
            .credential
            .current
            .as_ref()
            .is_none_or(|credential| {
                layer2_core::seconds_from_rfc3339(&credential.expires_at).is_none_or(|expiry| {
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(expiry)
                        <= std::time::SystemTime::now()
                })
            })
        || sandbox.credential.pending.is_some()
    {
        return Err(Error::Refused);
    }
    Ok(Scope {
        creation,
        runtime: process.clone(),
    })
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

pub(super) fn valid_conversation(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 512
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

// formal: blocked — Check initial enrollment before reading the live start fence. | std::time::SystemTime in live_start_fence | agent_tool_initial_candidate and agent_tool_enrollment_fence prove the pure checks. | agent_tool_authority::initial_tool_enrollment_requires_unpublished_start_fence
pub(super) fn new_agent(agent: &Agent) -> bool {
    agent_tool_initial_candidate(
        agent.status,
        agent.ready_at.as_deref(),
        agent.conversation.conversation_id.as_deref(),
    ) && agent_tool_enrollment_fence(live_start_fence(agent))
}
