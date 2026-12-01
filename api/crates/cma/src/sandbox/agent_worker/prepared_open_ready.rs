//! Complete an actually opened prepared conversation and publish Ready in one commit.
use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    AgentWorkMutation, PreparedAgentOpenContext, SandboxStoreError, VersionedWorktree,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentStatus, AgentWorkStep, SandboxEventKind, WorktreeStatus,
};

use super::support::{
    bump_log_sequence, claimed_fence, record_receipt, AgentContext, RequestEvidence,
};
use super::AgentWorker;
use crate::sandbox::live_agents::{LiveAgentAttachment, LiveAgentTarget};

mod connection;
#[cfg(test)]
mod recovery;

impl AgentWorker {
    pub(super) async fn publish_prepared_open_ready(
        &self,
        agent: &Agent,
        context: &AgentContext,
        evidence: &RequestEvidence,
        attachment: &LiveAgentAttachment,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let first_ready = agent.ready_at.is_none();
        let publication_started = tokio::time::Instant::now();
        let identity = attachment.identity();
        if agent.work.warm_conversation_id.as_deref() != Some(identity.conversation_id.as_str())
            || agent.conversation.settings.is_some()
            || !agent.profile.content.skills.is_empty()
            || !crate::agent_lifecycle::guidance::is_prepared_prompt(
                &agent.profile.content.system_prompt,
            )
            || agent.work.resolved_skills.as_deref() != Some(&[])
        {
            return Ok(false);
        }
        let observed = PreparedAgentOpenContext {
            sandbox: context.sandbox.clone(),
            workspace: context.workspace.clone(),
            worktree: context.worktree.clone(),
        };
        let committed = self
            .retry_startup_publication(agent.clone(), &context.sandbox, now, |current, at| {
                let observed = observed.clone();
                let evidence = evidence.clone();
                let identity = identity.clone();
                async move {
                    let fence = claimed_fence(&current, &self.config.holder)?;
                    let target = LiveAgentTarget {
                        agent_id: current.id.clone(),
                        conversation_id: identity.conversation_id.clone(),
                        runtime_generation: identity.runtime_generation,
                    };
                    let staged = self
                        .dependencies
                        .registry
                        .staged_attachment(&target, fence)
                        .map_err(|_| SandboxStoreError::Conflict)?;
                    if staged
                        .as_ref()
                        .is_none_or(|staged| staged.identity() != identity)
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    let mutation = prepared_ready_mutation(
                        current,
                        &observed,
                        evidence,
                        &self.config.holder,
                        at,
                    )?;
                    self.dependencies
                        .store
                        .commit_prepared_agent_open_ready(mutation, observed)
                        .await
                }
            })
            .await?;
        if committed && first_ready {
            let ready_at = SystemTime::now();
            let publish_ready_ms = publication_started.elapsed().as_millis() as u64;
            let startup_phases = self.take_startup_timing(&agent.id);
            self.schedule_completion_event(
                agent.clone(),
                "prepared",
                "warm",
                super::create_completion::CompletionTiming {
                    admission_ms: None,
                    admitted_desktop: None,
                    admitted_machine_included: None,
                    ready_at,
                    publish_ready_ms,
                    startup_phases,
                },
            );
        }
        Ok(committed)
    }
}

fn prepared_ready_mutation(
    mut agent: Agent,
    observed: &PreparedAgentOpenContext,
    evidence: RequestEvidence,
    holder: &str,
    now: SystemTime,
) -> Result<AgentWorkMutation, SandboxStoreError> {
    let expected = agent.revision;
    let fence = claimed_fence(&agent, holder)?;
    let stamp = rfc3339_at(now);
    let conversation_id = agent
        .work
        .warm_conversation_id
        .clone()
        .ok_or(SandboxStoreError::Conflict)?;
    agent.conversation.conversation_id = Some(conversation_id.clone());
    agent.conversation.runtime_generation = Some(1);
    record_receipt(&mut agent, evidence, &stamp)?;
    agent
        .work
        .advance(
            holder,
            fence,
            AgentWorkStep::PublishConnection,
            stamp.clone(),
        )
        .map_err(|_| SandboxStoreError::Conflict)?;
    agent
        .transition(AgentStatus::Ready, stamp.clone(), None)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let mut tree = observed.worktree.clone();
    tree.transition(WorktreeStatus::Ready)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let logs = vec![
        AgentLogKind::WorkStepCompleted {
            step: AgentWorkStep::OpenConversation,
        },
        AgentLogKind::ConversationOpened {
            conversation_id,
            runtime_generation: 1,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
    ];
    bump_log_sequence(&mut agent, logs.len())?;
    Ok(AgentWorkMutation {
        expected_agent_revision: expected,
        holder: holder.into(),
        fence,
        worktree: Some(VersionedWorktree {
            expected_revision: observed.worktree.revision,
            worktree: tree,
        }),
        appended_at: stamp,
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }),
        agent,
        agent_logs: logs,
    })
}

#[cfg(test)]
mod tests;

/// Native attachment retained by the prepared transfer. Its receiver fence is
/// the Sandbox transfer fence. The separate Agent startup fence owns Ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::sandbox) struct VerifiedPreparedTransfer {
    pub(in crate::sandbox) attachment: layer3_adapter::hosted::HostedAttachmentIdentity,
    pub(in crate::sandbox) conversation_generation: u64,
    pub(in crate::sandbox) worktree: layer3_adapter::wire::v4::PreparedAgentResources,
    pub(in crate::sandbox) request_sha256: String,
    pub(in crate::sandbox) startup_operation_id: String,
    pub(in crate::sandbox) startup_fence: u64,
    pub(in crate::sandbox) command_id: Option<layer2_core::ids::AgentCommandId>,
    pub(in crate::sandbox) command_hold: Option<String>,
}

/// Verify the prepared receiver and original Agent before proposing Ready.
/// Phase C must recheck the Agent startup lease and its own command custody.
pub(in crate::sandbox) fn verify_prepared_transfer(
    startup: &layer2_core::sandbox::store::AgentStartupClaim,
    transfer_lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    request: &layer3_adapter::wire::v4::PrepareAgentResourcesRequest,
    reply: &layer3_adapter::wire::v4::PrepareAgentResourcesResponse,
) -> Result<VerifiedPreparedTransfer, SandboxStoreError> {
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

    let agent = &startup.agent;
    let sandbox = &startup.sandbox;
    let workspace = &startup.workspace;
    let worktree = &startup.worktree;
    let binding = sandbox
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::Conflict)?;
    let home_identity = home.identity().map_err(|_| SandboxStoreError::Conflict)?;
    let provenance = request
        .provenance
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let transfer_key = transfer_lease
        .effect_keys(sandbox.id.as_str())
        .supervisor_operation_key("prepare_agent_resources");
    let expected = crate::sandbox::runtime_mapping::runtime_options(agent, sandbox, worktree);
    let received = &reply.receipt.resources;
    let conversation = reply.receipt.conversation_id.to_string();
    let command = startup.first_command.as_ref();
    if transfer_lease.op_kind != MajorOpKind::ClaimPreparedSandbox
        || transfer_lease.phase != OpExecPhase::Executing
        || transfer_lease.op_id.is_empty()
        || transfer_lease.originating_fence() == 0
        || transfer_lease.originating_fence() > transfer_lease.op_fence
        || startup.sandbox_fence != Some(transfer_lease.op_fence)
        || startup.lease.op_kind != MajorOpKind::StartAgent
        || startup.lease.phase != OpExecPhase::Executing
        || startup.lease.op_id.is_empty()
        || startup.lease.originating_fence() == 0
        || startup.lease.originating_fence() > startup.lease.op_fence
        || agent.status != AgentStatus::Starting
        || agent.requested_stop_reason.is_some()
        || agent.sandbox_id != sandbox.id
        || agent.workspace_id != workspace.id
        || agent.worktree_id != worktree.id
        || agent.owner != sandbox.owner
        || agent.owner != workspace.owner
        || agent.owner != worktree.owner
        || workspace.sandbox_id != sandbox.id
        || worktree.workspace_id != workspace.id
        || worktree.sandbox_id != sandbox.id
        || worktree.agent_id.as_ref() != Some(&agent.id)
        || request.authority_fence != transfer_lease.op_fence
        || reply.authority_fence != request.authority_fence
        || provenance.originating_fence != transfer_lease.originating_fence()
        || provenance.runtime.sandbox_id != sandbox.id.as_str()
        || Some(provenance.runtime.generation) != binding.provision_generation
        || provenance.runtime.generation == 0
        || !binding.valid_boot_id()
        || Some(provenance.runtime.boot_id.as_str()) != binding.boot_id.as_deref()
        || provenance.runtime.home_identity != home_identity
        || provenance.workspace_id.as_deref() != Some(workspace.id.as_str())
        || request.request.rt_op_id != transfer_key.as_str()
        || reply.receipt.rt_op_id != transfer_key.as_str()
        || request.request.resources.agent_id != expected.slot
        || request.request.resources.worktree.workspace != workspace.name
        || request.request.resources.worktree.name != worktree.name
        || workspace.resolved_commit.as_ref() != Some(&request.request.resources.base)
        || received.base_commit != request.request.resources.base
        || (!worktree.base_commit.is_empty() && received.base_commit != worktree.base_commit)
        || received.agent_id != expected.slot
        || received.worktree_path != worktree.path
        || received.branch != worktree.branch
        || received.home != expected.home_directory
        || request.request.conversation_id != reply.receipt.conversation_id
        || agent.work.warm_conversation_id.as_deref() != Some(conversation.as_str())
        || conversation.is_empty()
        || conversation.len() > 512
        || conversation.trim() != conversation
        || conversation.chars().any(char::is_control)
        || reply.receipt.output_stream_id.is_nil()
        || startup.first_command_hold.as_ref().is_some_and(|hold| {
            !command
                .is_some_and(|receipt| hold == &format!("command:{}", receipt.envelope.command_id))
        })
        || command.is_some_and(|receipt| {
            receipt.envelope.agent_id != agent.id || receipt.validate_integrity().is_err()
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
    let generation = agent
        .conversation
        .runtime_generation
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let payload = &request.request;
    // The receiver's stable request identity binds credential custody routing
    // without retaining or fingerprinting the credential bytes themselves.
    let request_sha256 = layer2_core::profiles::content_digest(&(
        &payload.rt_op_id,
        (
            payload.credential.custody_generation,
            &payload.credential.github_route,
        ),
        &payload.resources,
        &payload.conversation_id,
        &payload.launch,
    ))
    .map_err(|_| SandboxStoreError::Conflict)?;
    Ok(VerifiedPreparedTransfer {
        attachment: layer3_adapter::hosted::HostedAttachmentIdentity {
            runtime: layer3_adapter::RuntimeHandle(binding.runtime_id.clone()),
            slot: received.agent_id.clone(),
            authority_fence: reply.authority_fence,
            boot_id: provenance.runtime.boot_id.clone(),
            rt_op_id: reply.receipt.rt_op_id.clone(),
            conversation_id: reply.receipt.conversation_id.clone(),
            stream_id: Some(reply.receipt.output_stream_id),
        },
        conversation_generation: generation,
        worktree: received.clone(),
        request_sha256,
        startup_operation_id: startup.lease.op_id.clone(),
        startup_fence: startup.lease.op_fence,
        command_id: command.map(|receipt| receipt.envelope.command_id.clone()),
        command_hold: startup.first_command_hold.clone(),
    })
}
