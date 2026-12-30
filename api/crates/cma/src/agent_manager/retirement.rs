use super::*;
use cma_operation_runner::receiver_maintenance::{
    cooperative_handoff_blocked, inactive_retirement_eligible, ReceiverRetirementFacts,
};
use layer2_core::{
    agent_ownership::{Authority, OwnershipError, RetirementIntent},
    sandbox::{Agent, AgentStatus},
};

// formal: blocked — Read active work from the legacy authority and the admitted turn from the Agent aggregate. | placement_change_does_not_revoke_a_live_turn_after_the_grace_period
pub(super) fn has_cooperative_handoff_blocker(authority: &Authority, agent: &Agent) -> bool {
    cooperative_handoff_blocked(
        authority.has_active_work(),
        agent.conversation.active_turn.is_some(),
    )
}

// formal: blocked — Project the legacy Agent status, work lease, and pending work into the runner facts. | inactive_receiver_retains_each_kind_of_pending_work
pub(super) fn inactive_receiver(agent: &Agent) -> bool {
    inactive_retirement_eligible(ReceiverRetirementFacts {
        terminal: matches!(
            agent.status,
            AgentStatus::Stopped | AgentStatus::Failed | AgentStatus::Deleted
        ),
        active_turn: agent.conversation.active_turn.is_some(),
        stop_requested: agent.requested_stop_reason.is_some(),
        operation_pending: agent.operation_lease().is_some(),
        cleanup_pending: !agent.work.cleanup_debt.is_empty(),
    })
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
