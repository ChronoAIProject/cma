use super::*;
use layer2_core::{
    agent_ownership::{Authority, OwnershipError, RetirementIntent},
    sandbox::{Agent, AgentStatus},
};

pub(super) fn has_retirement_work(agent: &Agent) -> bool {
    agent.status == AgentStatus::Starting
        || agent.conversation.active_turn.is_some()
        || agent.requested_stop_reason.is_some()
        || agent.operation_lease().is_some()
        || !agent.work.cleanup_debt.is_empty()
}

pub(super) fn has_cooperative_handoff_blocker(authority: &Authority, agent: &Agent) -> bool {
    authority.has_active_work() || agent.conversation.active_turn.is_some()
}

pub(super) fn inactive_receiver(agent: &Agent) -> bool {
    matches!(
        agent.status,
        AgentStatus::Stopped | AgentStatus::Failed | AgentStatus::Deleted
    ) && !has_retirement_work(agent)
}

impl AgentManager {
    // Control-only ownership of retired Agents must not consume capacity forever.
    // Round-robin bounded inspection also covers owners acquired by maintenance.
    pub(super) async fn retire_inactive(&self) -> Result<(), OwnershipError> {
        let owned = self.coordinator.owned().await;
        self.containment_times.lock().unwrap().retain(&owned);
        if owned.is_empty() {
            return Ok(());
        }
        let start = self.retired_cursor.fetch_add(4, Ordering::Relaxed) % owned.len();
        for index in 0..owned.len().min(4) {
            let authority = &owned[(start + index) % owned.len()];
            // Receiver cancellation and unconfirmed retirements have their own
            // bounded cleanup and retry paths.
            if authority.receiver_cancelled() || authority.is_retiring() {
                continue;
            }
            let observed = tokio::time::timeout(
                Duration::from_secs(2),
                self.store.get_agent(&authority.token.agent_id),
            )
            .await;
            let retired = match observed {
                Ok(Ok(agent)) => agent.as_ref().is_none_or(inactive_receiver),
                _ => continue,
            };
            let eligible = self.containment_times.lock().unwrap().eligible(
                authority,
                RetirementIntent::Inactive,
                retired,
            );
            if eligible {
                self.registry.detach_owner(&authority.token);
                match self.handoff_receiver(authority).await {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        self.contained
                            .contain("inactive_retirement", authority, error)?;
                        continue;
                    }
                }
                self.containment_times
                    .lock()
                    .unwrap()
                    .remove(&authority.token);
            }
        }
        Ok(())
    }
}
