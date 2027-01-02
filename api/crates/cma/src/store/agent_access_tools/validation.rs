use super::*;
use crate::store::agent_tool_open::{live_start_fence, valid_fence};
use cma_access::agent_tool_admission::{tool_initial_enrollment, tool_scope_admitted};
pub(super) use cma_access::agent_tool_authority::agent_tool_conversation_id as valid_conversation;
use cma_access::agent_tool_authority::{
    agent_tool_worktree_access, AgentToolLineage, AgentToolWorktree,
};
use cma_access::startup_credential::{
    startup_credential_access, StartupCredentialAccess, StartupCredentialKey,
};
use cma_core_store::agent_tool_attachment_admission::tool_retained_attachment;
use cma_operation_runner::fenced_timeout::start_agent_enrollment::{
    startup_retained_tool_step, startup_tool_clock, startup_tool_scope_step,
    StartupRetainedToolStep, StartupToolScopeStep,
};
use layer2_core::sandbox::store::AgentProvenanceSnapshot;
use layer2_core::sandbox::{Agent, SandboxCredentialAuthority};

pub(super) fn scope(snapshot: &AgentProvenanceSnapshot, runtime: &RuntimeHandle) -> Result<Scope> {
    open_scope(snapshot, runtime, None)
}

// formal: blocked — Authorize the stored managed lineage and requested runtime. | cross-crate call | cma-access proves tool_scope_admitted. CMA reads the original records, live fence and key times. | store::agent_access_tools::tests::access_authority_refuses_changed_lineage_provenance_and_open_fence
pub(super) fn open_scope(
    snapshot: &AgentProvenanceSnapshot,
    runtime: &RuntimeHandle,
    numbered_fence: Option<u64>,
) -> Result<Scope> {
    let lineage = &snapshot.resource.lineage;
    let sandbox = &lineage.sandbox;
    let parents = lineage
        .agent
        .as_ref()
        .zip(lineage.worktree.as_ref())
        .zip(lineage.workspace.as_ref())
        .zip(sandbox.runtime.as_ref());
    let mut creation = None;
    let mut matches = None;
    let (agent, process, creation) = loop {
        let creation_ref = creation.as_ref().map(std::result::Result::as_ref);
        match startup_tool_scope_step(parents, creation_ref.as_ref(), matches) {
            StartupToolScopeStep::ReadCreation((((agent, _), _), _)) => {
                creation = Some(snapshot.creation_provenance(&agent.id));
            }
            StartupToolScopeStep::CheckLineage((((agent, tree), workspace), process), _) => {
                let worktree = agent_tool_worktree_access(tree.status);
                let fence = if matches!(worktree, AgentToolWorktree::NeedsLiveStartFence) {
                    live_start_fence(agent)
                } else {
                    None
                };
                matches = Some(tool_scope_admitted(
                    sandbox.credential.source.is_managed(),
                    AgentToolLineage {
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
                    },
                    &process.runtime_id,
                    &runtime.0,
                    process.provision_generation,
                ));
            }
            StartupToolScopeStep::ReadCredential((((agent, _), _), process), creation) => {
                break (agent, process, creation.clone());
            }
            StartupToolScopeStep::Refuse => return Err(Error::Refused),
        }
    };
    let credential = &sandbox.credential;
    let current = credential.current.as_ref().map(credential_key);
    let pending = credential.pending.as_ref().map(credential_key);
    let now = startup_tool_clock(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs()),
    );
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
// formal: blocked — Retain setup authority through the original live fence or exact completed lease. | cross-crate call | cma-core-store proves tool_retained_attachment. CMA validates request identity first and reads settled fields only after live validation refuses. | store::agent_access_tools::transport_tests::mongo_retained_transport_uses_completed_connection_lease
pub(super) fn retained_request(
    snapshot: &AgentProvenanceSnapshot,
    request: &AgentOpenRequest,
    fence: u64,
) -> Result<()> {
    let agent = snapshot.resource.lineage.agent.as_ref();
    let mut identity = None;
    let mut fence_matches = None;
    loop {
        match startup_retained_tool_step(identity, agent, fence_matches) {
            StartupRetainedToolStep::ReadIdentity => {
                identity = Some(crate::store::agent_tool_open::matches(
                    &snapshot.resource.lineage,
                    request,
                ));
            }
            StartupRetainedToolStep::CheckFence(agent) => {
                fence_matches = Some(tool_retained_attachment(
                    fence,
                    |requested| valid_fence(agent, request, requested),
                    || {
                        (
                            agent.status,
                            agent.operation_lease().is_some(),
                            agent.operation_fence(),
                        )
                    },
                ));
            }
            StartupRetainedToolStep::Accept => return Ok(()),
            StartupRetainedToolStep::Refuse => return Err(Error::Refused),
        }
    }
}

fn request_identity(snapshot: &AgentProvenanceSnapshot, request: &AgentOpenRequest) -> Result<()> {
    if !crate::store::agent_tool_open::matches(&snapshot.resource.lineage, request) {
        return Err(Error::Refused);
    }
    Ok(())
}

// formal: blocked — Authorize enrollment before reading the live start fence. | cross-crate call | cma-access proves tool_initial_enrollment. CMA reads the clock and lease through the lazy callback. | store::agent_access_tools::tests::access_rollout_enrolls_only_initial_open_and_capability_parser_is_exact
pub(super) fn new_agent(agent: &Agent) -> bool {
    tool_initial_enrollment(
        agent.status,
        agent.ready_at.as_deref(),
        agent.conversation.conversation_id.as_deref(),
        || live_start_fence(agent),
    )
}
