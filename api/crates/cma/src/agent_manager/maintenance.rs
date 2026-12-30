use super::*;
use cma_operation_runner::{
    receiver::{receiver_custody_retry, receiver_retry_batch, RETRIES_PER_PASS},
    receiver_maintenance::{
        admit_unconfirmed_retirement, observe_receiver_handoff, run_receiver_maintenance,
        ReceiverHandoffAction, ReceiverMaintenanceStep, UnconfirmedRetirementCheck,
    },
};
use layer2_core::agent_ownership::{Authority, BackgroundHandoffError, OwnershipError};

impl AgentManager {
    // formal: blocked — Await handoff and custody reads selected by observe_receiver_handoff and receiver_handoff_action. | receiver_handoff_samples_cancellation_only_after_failure
    pub(super) async fn handoff_receiver(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, BackgroundHandoffError> {
        let observed = self
            .coordinator
            .handoff_background_classified(authority)
            .await;
        match observe_receiver_handoff(observed, || authority.receiver_cancelled()) {
            ReceiverHandoffAction::ReturnStatus(completed) => Ok(completed),
            ReceiverHandoffAction::RecheckCancelled(error) => {
                authority.log_receiver_handoff_failure(
                    "cancelled_receiver_cleanup",
                    &error.into_ownership_error(),
                    "Receiver cleanup pending; healthy ownership continues",
                );
                match self.coordinator.forget_cancelled(authority).await {
                    Ok(complete) => Ok(complete),
                    Err(error) => {
                        authority.log_receiver_handoff_failure(
                            "cancelled_owner_observation",
                            &error,
                            "Cancelled ownership retained until durable observation succeeds",
                        );
                        Ok(false)
                    }
                }
            }
            ReceiverHandoffAction::ReturnError(error) => Err(error),
        }
    }

    // formal: blocked — Apply the maintenance steps through the coordinator, contained receivers, and timing map. | receiver_maintenance_awaits_steps_in_order
    pub(super) async fn maintain_receivers(
        &self,
        candidates: Vec<Arc<Authority>>,
    ) -> Result<(), OwnershipError> {
        use ReceiverMaintenanceStep::*;

        run_receiver_maintenance(
            self.coordinator.contains_failures(),
            (candidates, Vec::new()),
            |(mut candidates, mut completed), step| async move {
                match step {
                    ServiceRetirements => {
                        self.service_retirements(std::mem::take(&mut candidates))
                            .await?;
                    }
                    PollAcquisitions => self.coordinator.poll_acquisitions().await?,
                    RetireInactive => self.retire_inactive().await?,
                    RetryContained => {
                        completed = self
                            .contained
                            .retry(&self.coordinator, |authority| async move {
                                self.handoff_receiver(&authority).await
                            })
                            .await?;
                    }
                    ClearCompletedTimings => {
                        for token in std::mem::take(&mut completed) {
                            self.containment_times.lock().unwrap().remove(&token);
                        }
                    }
                    RecoverUnconfirmed => self.recover_unconfirmed_retirements().await?,
                    MaintainHandoffs => {
                        self.maintain_handoffs(std::mem::take(&mut candidates))
                            .await?;
                    }
                }
                Ok((candidates, completed))
            },
        )
        .await
    }

    async fn maintain_handoffs(
        &self,
        candidates: Vec<Arc<Authority>>,
    ) -> Result<(), OwnershipError> {
        let cancelled = self.coordinator.cancelled_receivers().await;
        for authority in cancelled.into_iter().chain(candidates) {
            if authority.receiver_cancelled() {
                self.registry.detach_owner(&authority.token);
                // A failed receiver remains fenced and is retried independently
                // of healthy owners. Only confirmed revocation releases a lease.
                if self
                    .handoff_receiver(&authority)
                    .await
                    .map_err(BackgroundHandoffError::into_ownership_error)?
                {
                    self.containment_times
                        .lock()
                        .unwrap()
                        .remove(&authority.token);
                }
                continue;
            }
            if !authority.is_current() {
                continue;
            }
            let observed = tokio::time::timeout(
                Duration::from_secs(2),
                self.store.get_agent(&authority.token.agent_id),
            )
            .await;
            let Ok(Ok(agent)) = observed else {
                continue;
            };
            if !self.cooperative_retirement_eligible(&authority, agent.as_ref()) {
                continue;
            }
            self.release_displaced_lease(&authority, agent.as_ref())
                .await;
            self.registry.detach_owner(&authority.token);
            match self.handoff_receiver(&authority).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    self.contained
                        .contain("current_handoff", &authority, error)?;
                    continue;
                }
            }
            self.containment_times
                .lock()
                .unwrap()
                .remove(&authority.token);
        }
        Ok(())
    }

    async fn recover_unconfirmed_retirements(&self) -> Result<(), OwnershipError> {
        let unconfirmed: Vec<_> = self
            .coordinator
            .owned()
            .await
            .into_iter()
            .filter(|authority| {
                admit_unconfirmed_retirement(|check| match check {
                    UnconfirmedRetirementCheck::Retiring => authority.is_retiring(),
                    UnconfirmedRetirementCheck::Cancelled => authority.receiver_cancelled(),
                    UnconfirmedRetirementCheck::Current => authority.is_current(),
                    UnconfirmedRetirementCheck::Unpublished => authority.is_unpublished(),
                    UnconfirmedRetirementCheck::Contained => self.contained.contains(authority),
                })
            })
            .collect();
        if unconfirmed.is_empty() {
            return Ok(());
        }
        let cursor = self
            .unconfirmed_cursor
            .fetch_add(RETRIES_PER_PASS, Ordering::Relaxed);
        let plan = receiver_retry_batch(cursor, unconfirmed.len()).expect("unconfirmed is nonempty");
        for authority in unconfirmed.iter().cycle().skip(plan.start).take(plan.count) {
            let observed = self
                .coordinator
                .forget_unconfirmed_retirement(authority)
                .await;
            if !receiver_custody_retry(observed)? {
                self.containment_times
                    .lock()
                    .unwrap()
                    .remove(&authority.token);
                continue;
            }
            self.registry.detach_owner(&authority.token);
            match self.handoff_receiver(authority).await {
                Ok(true) => {
                    self.containment_times
                        .lock()
                        .unwrap()
                        .remove(&authority.token);
                }
                Ok(false) => {}
                Err(error) => {
                    self.contained
                        .contain("unconfirmed_retirement", authority, error)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "maintenance_tests.rs"]
mod tests;
