use cma_sandbox_domain::connection_recovery::{
    agent_reattaches, ConversationText, ReattachAgent, ReattachLease,
};

use super::{Agent, AgentId};
use crate::sandbox::retained_operation_recovery::{
    retained_recovery, RecoveryAction, ReplayEvidence,
};
use crate::sandbox::AgentStatus;
use crate::SandboxId;

/// Content-free durable identity used to reconcile runtime attachments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentConnectionRecoveryCandidate {
    pub agent_id: AgentId,
    pub sandbox_id: SandboxId,
    pub conversation_id: String,
    pub runtime_generation: u64,
    pub revision: u64,
    /// A validated discovery observation may skip a no-op recovery read. This
    /// is not write authority: eligible recovery still rereads and fences state.
    pub recovery_eligible: bool,
    /// Whether the Agent has active work (`Working`/`WaitingApproval`, active
    /// turn, unsettled first message or operation) requiring eager background attachment.
    pub active_work: bool,
    /// Monotonic applied revision from the same validated Agent observation.
    /// This can skip completed maintenance, never authorize a new write.
    pub managed_guidance_revision: u64,
    /// Discovery may defer maintenance at a busy or unconfigured boundary.
    /// A true value never authorizes a write; admission rereads and fences it.
    pub managed_context_eligible: bool,
}

impl AgentConnectionRecoveryCandidate {
    pub fn from_agent(agent: &Agent) -> Option<Self> {
        let conversation_id = agent
            .conversation
            .conversation_id
            .as_ref()
            .filter(|id| !id.trim().is_empty() && id.len() <= 512)?;
        let runtime_generation = agent
            .conversation
            .runtime_generation
            .filter(|value| *value > 0)?;
        agent.status.is_live().then(|| Self {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            conversation_id: conversation_id.clone(),
            runtime_generation,
            revision: agent.revision,
            recovery_eligible: agent_reattaches(&Self::reattach_agent(agent)),
            active_work: needs_eager_attachment(agent),
            managed_guidance_revision: agent.conversation.managed_guidance_revision,
            managed_context_eligible: crate::sandbox::agent_live_skills::idle(agent)
                && agent.settings().validate().is_ok(),
        })
    }

    /// Copy the stored fields that allow the Agent to reattach.
    pub fn reattach_agent(agent: &Agent) -> ReattachAgent {
        ReattachAgent {
            status: agent.status,
            conversation: agent
                .conversation
                .conversation_id
                .as_ref()
                .map(|id| ConversationText {
                    bytes: id.len(),
                    trimmed_bytes: id.trim().len(),
                }),
            runtime_generation: agent.conversation.runtime_generation,
            stop_requested: agent.requested_stop_reason.is_some(),
            operation_fence: agent.operation_fence(),
            lease: agent.operation_lease().map(|lease| ReattachLease {
                kind: lease.op_kind,
                phase: lease.phase,
                fence: lease.op_fence,
            }),
        }
    }
}

fn needs_eager_attachment(agent: &Agent) -> bool {
    !matches!(agent.status, AgentStatus::Ready)
        || agent.conversation.active_turn.is_some()
        || agent.conversation.operation.as_ref().is_some_and(|op| {
            !matches!(
                retained_recovery(op.intent.kind(), op.state, ReplayEvidence::Pending),
                RecoveryAction::None
            )
        })
        || agent
            .conversation
            .first_message
            .as_ref()
            .is_some_and(|first| !first.is_terminal())
}
