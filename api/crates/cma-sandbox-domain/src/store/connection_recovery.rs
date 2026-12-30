use super::{Agent, AgentId};
use crate::sandbox::retained_operation_recovery::{
    retained_recovery, RecoveryAction, ReplayEvidence,
};
use crate::sandbox::AgentStatus;
use crate::SandboxId;
use cma_sandbox_domain::agent_connection_rules::{reconnect_custody, reconnect_incarnation};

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
        let (conversation_id, runtime_generation) = reconnect_incarnation(
            agent.conversation.conversation_id.as_deref(),
            agent.conversation.runtime_generation,
        )?;
        agent.status.is_live().then(|| Self {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            conversation_id: conversation_id.to_owned(),
            runtime_generation,
            revision: agent.revision,
            recovery_eligible: reconnect_custody(
                agent.status,
                agent.requested_stop_reason.as_ref(),
                agent.operation_lease(),
                agent.operation_fence(),
            ),
            active_work: needs_eager_attachment(agent),
            managed_guidance_revision: agent.conversation.managed_guidance_revision,
            managed_context_eligible: crate::sandbox::agent_live_skills::idle(agent)
                && agent.settings().validate().is_ok(),
        })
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
