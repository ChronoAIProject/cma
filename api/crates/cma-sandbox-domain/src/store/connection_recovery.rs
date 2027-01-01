use cma_types::{AgentId, SandboxId};

use crate::agent::discovery::{connection_plan, ConnectedAgent};
use crate::agent::Agent;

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
    // formal: core — Pass the stored connection and every open part of the Agent, and copy the plan. | agent::discovery::connection_plan
    pub fn from_agent(agent: &Agent) -> Option<Self> {
        let conversation = &agent.conversation;
        let settings = agent.settings();
        let plan = connection_plan(ConnectedAgent {
            status: agent.status,
            stop: agent.requested_stop_reason.as_ref(),
            lease: agent.operation_lease(),
            fence: agent.operation_fence(),
            settled: agent.work.is_settled(),
            conversation: conversation.conversation_id.as_deref(),
            generation: conversation.runtime_generation,
            active_turn: conversation.active_turn,
            queued: &conversation.queued_messages,
            first_message: conversation
                .first_message
                .as_ref()
                .map(|message| message.state),
            operation: conversation
                .operation
                .as_ref()
                .map(|operation| (operation.intent.kind(), operation.state)),
            settings: &settings,
        })?;
        Some(Self {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            conversation_id: plan.conversation.to_owned(),
            runtime_generation: plan.generation,
            revision: agent.revision,
            recovery_eligible: plan.recoverable,
            active_work: plan.active_work,
            managed_guidance_revision: conversation.managed_guidance_revision,
            managed_context_eligible: plan.takes_context,
        })
    }
}
