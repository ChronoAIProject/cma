use super::*;
use layer2_core::{
    agent_ownership::OwnershipError,
    sandbox::{Agent, AgentStatus},
};

pub(super) fn has_retirement_work(agent: &Agent) -> bool {
    agent.status == AgentStatus::Starting
        || agent.conversation.active_turn.is_some()
        || agent.requested_stop_reason.is_some()
        || agent.work.step.is_pending()
        || agent.work.lease.is_some()
        || !agent.work.cleanup_debt.is_empty()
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
            let eligible = {
                let mut since = self.retired_since.lock().unwrap();
                if retired {
                    since
                        .entry(authority.token.agent_id.clone())
                        .or_insert_with(Instant::now)
                        .elapsed()
                        >= Duration::from_secs(60)
                } else {
                    since.remove(&authority.token.agent_id);
                    false
                }
            };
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
                self.retired_since
                    .lock()
                    .unwrap()
                    .remove(&authority.token.agent_id);
            }
        }
        Ok(())
    }
}
