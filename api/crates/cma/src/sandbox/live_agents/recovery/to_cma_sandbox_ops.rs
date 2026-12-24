//! Definitions that move to `cma-sandbox-ops`.

use super::*;

pub(super) const MAX_ON_DEMAND_ATTACHMENTS: usize = 1024;

/// Tracks idle `Ready` Agents that an admitted command or interaction actively
/// needs attached, keeping freshly revived dormant slots unmaterialized until
/// demand arrives.
pub(crate) struct OnDemandAttachments {
    pub(super) requested: Mutex<HashMap<AgentId, Instant>>,
    pub(super) wake: Arc<Notify>,
}

impl OnDemandAttachments {
    pub(crate) fn new(wake: Arc<Notify>) -> Self {
        Self {
            requested: Mutex::new(HashMap::new()),
            wake,
        }
    }

    pub(crate) fn request(&self, agent_id: &AgentId) {
        let now = Instant::now();
        let mut requested = self
            .requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if requested.len() >= MAX_ON_DEMAND_ATTACHMENTS {
            requested.retain(|_, until| now < *until);
        }
        requested.insert(agent_id.clone(), now + ON_DEMAND_ATTACHMENT_TTL);
        drop(requested);
        self.wake.notify_one();
    }

    pub(crate) fn is_requested(&self, agent_id: &AgentId) -> bool {
        let now = Instant::now();
        self.requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(agent_id)
            .is_some_and(|until| now < *until)
    }

    pub(crate) fn clear(&self, agent_id: &AgentId) {
        self.requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(agent_id);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveAgentAttachmentIdentity {
    pub(crate) agent_id: AgentId,
    pub(crate) conversation_id: String,
    pub(crate) runtime_generation: u64,
    pub(crate) authority_fence: u64,
    pub(crate) nonce: u64,
}

impl super::super::LiveAgentAttachment {
    pub(crate) fn identity(&self) -> LiveAgentAttachmentIdentity {
        LiveAgentAttachmentIdentity {
            agent_id: self.agent_id.clone(),
            conversation_id: self.conversation_id.clone(),
            runtime_generation: self.runtime_generation,
            authority_fence: self.authority_fence,
            nonce: self.nonce,
        }
    }
}
