use super::*;
use cma_access::startup_credential::{
    startup_credential_access, StartupCredentialAccess, StartupCredentialKey,
};
use crate::store::agent_tool_open::{live_start_fence, settled_initial_fence, valid_fence};
use layer2_core::sandbox::store::AgentProvenanceSnapshot;
use layer2_core::sandbox::{Agent, AgentStatus, SandboxCredentialAuthority, SandboxStatus, WorktreeStatus};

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
    let tree_ready = tree.status == WorktreeStatus::Ready
        || (tree.status == WorktreeStatus::Creating && live_start_fence(agent).is_some());
    if !sandbox.credential.source.is_managed()
        || !(agent.status.is_live() || agent.status == AgentStatus::Restarting)
        || agent.requested_stop_reason.is_some()
        || agent.stopped_at.is_some()
        || agent.deleted_at.is_some()
        || sandbox.status != SandboxStatus::Active
        || workspace.status != layer2_core::sandbox::WorkspaceStatus::Ready
        || !tree_ready
        || tree.agent_id.as_ref() != Some(&agent.id)
        || process.runtime_id != runtime.0
        || process.provision_generation.is_none_or(|value| value == 0)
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

pub(super) fn valid_conversation(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 512
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

pub(super) fn new_agent(agent: &Agent) -> bool {
    agent.status == AgentStatus::Starting
        && agent.ready_at.is_none()
        && agent.conversation.conversation_id.is_none()
        && live_start_fence(agent).is_some()
}
