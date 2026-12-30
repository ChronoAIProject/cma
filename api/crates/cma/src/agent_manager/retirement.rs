use super::*;
use cma_operation_runner::{
    receiver::{receiver_retry_batch, RETRIES_PER_PASS},
    receiver_maintenance::{
        cooperative_handoff_blocked, inactive_retirement_eligible, inactive_retirement_observation,
        ReceiverRetirementFacts,
    },
};
use layer2_core::{
    agent_ownership::{Authority, OwnershipError, RetirementIntent},
    sandbox::{lifecycle::ActiveOpLease, Agent, AgentStopReason},
};

// formal: blocked — Read active work from the legacy authority and the admitted turn from the Agent aggregate. | placement_change_does_not_revoke_a_live_turn_after_the_grace_period
pub(super) fn has_cooperative_handoff_blocker(authority: &Authority, agent: &Agent) -> bool {
    cooperative_handoff_blocked(
        authority.active_work_count(),
        agent.conversation.active_turn,
    )
}

// formal: blocked — Project the legacy Agent status, work lease, and pending work into the runner facts. | inactive_receiver_retains_each_kind_of_pending_work
pub(super) fn inactive_receiver(agent: &Agent) -> bool {
    inactive_retirement_eligible(inactive_receiver_facts(agent))
}

fn inactive_receiver_facts(agent: &Agent) -> ReceiverRetirementFacts<&AgentStopReason, &ActiveOpLease> {
    ReceiverRetirementFacts {
        status: agent.status,
        active_turn: agent.conversation.active_turn,
        stop_request: agent.requested_stop_reason.as_ref(),
        operation: agent.operation_lease(),
        cleanup_count: agent.work.cleanup_debt.len(),
    }
}

impl AgentManager {
    // Control-only ownership of retired Agents must not consume capacity forever.
    // Round-robin bounded inspection also covers owners acquired by maintenance.
    // formal: blocked — Sample the store with a Tokio timeout and apply receiver_retry_batch and inactive_retirement_observation before the retirement timer and handoff. | receiver_maintenance::inactive_retirement_distinguishes_absence_from_read_failure
    pub(super) async fn retire_inactive(&self) -> Result<(), OwnershipError> {
        let owned = self.coordinator.owned().await;
        self.containment_times.lock().unwrap().retain(&owned);
        if owned.is_empty() {
            return Ok(());
        }
        let cursor = self.retired_cursor.fetch_add(RETRIES_PER_PASS, Ordering::Relaxed);
        let plan = receiver_retry_batch(cursor, owned.len()).expect("owned is nonempty");
        for authority in owned.iter().cycle().skip(plan.start).take(plan.count) {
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
            let evidence = match observed {
                Ok(Ok(agent)) => Ok(agent.as_ref().map(inactive_receiver_facts)),
                _ => Err(()),
            };
            let Some(retired) = inactive_retirement_observation(evidence) else {
                continue;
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
