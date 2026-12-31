use super::*;
use crate::agent_ownership::coordinator_lifecycle::{
    acquisition_finish, acquisition_finish_mode, drain_membership, drain_registration,
    drain_uses_maintenance_lock, late_grant_read_needed, retain_custody_error, AcquisitionFinish,
    AcquisitionFinishMode, DrainMembership, DrainRegistration,
};
use crate::agent_ownership::coordination::lease_operation::unresolved;
use crate::ownership::{drained_local_membership, local_member_row};

impl OwnershipCoordinator {
    pub async fn poll_acquisitions(&self) -> Result<(), OwnershipError> {
        if self.is_draining() {
            return Ok(());
        }
        let Ok(_admission) = self.acquisition.try_read() else {
            return Ok(());
        };
        let until = Instant::now() + Duration::from_secs(2);
        match self.finish_acquisitions(until, true).await {
            Ok(()) | Err(OwnershipError::Unavailable(_)) => {}
            Err(error) => return Err(error),
        }
        if !self.contains_failures() {
            // These tokens were never published and have no attached work.
            let unpublished = self
                .owned()
                .await
                .into_iter()
                .filter(|authority| authority.is_unpublished());
            let releases =
                stream::iter(unpublished).for_each_concurrent(4, |authority| async move {
                    let _ = self
                        .handoff(
                            &authority,
                            authority.revoke_transports_with_pauses(self.pause_lookup()),
                        )
                        .await;
                });
            let _ = tokio::time::timeout_at(until, releases).await;
        }
        Ok(())
    }
    /// Close admission and confirm the durable placement withdrawal before
    /// waiting for receiver work or releasing any of its authorities.
    // formal: core — Apply the checked activation, maintenance and heartbeat routes before confirming the durable draining row. | agent_ownership::coordinator_lifecycle::drain_membership
    pub async fn confirm_draining(&self, until: Instant) -> Result<(), OwnershipError> {
        self.stop_admission();
        let registered = self.is_registered();
        if matches!(
            drain_registration::<Member>(registered, None),
            DrainRegistration::WaitForActivation
        ) {
            // Registration checks the drain latch under this same lock. If
            // it was already in flight, its row may exist even after an error.
            let _activation =
                retirement::stage(until, async { Ok(self.acquisition.write().await) }).await?;
            let pending = {
                let registration = self.registration.lock().unwrap();
                drain_registration(registered, Some(&*registration))
            };
            if matches!(pending, DrainRegistration::CompleteUnregistered) {
                return Ok(());
            }
        }
        // A normal heartbeat and a durable withdrawal must reach the store in order.
        // stop_admission has already fenced local publication while this waits.
        let _maintenance = if drain_uses_maintenance_lock(self.policy) {
            Some(retirement::within(until, async { Ok(self.maintenance.lock().await) }).await?)
        } else {
            None
        };
        let heartbeat = retirement::stage(until, self.store.heartbeat(&self.instance_id, true)).await;
        let membership = match drain_membership(heartbeat) {
            DrainMembership::Confirm(membership) => membership,
            DrainMembership::ReadMembership => retirement::stage(until, self.store.membership()).await?,
            DrainMembership::Refuse(error) => return Err(error),
        };
        membership.require_compatible()?;
        let row = local_member_row(&membership, &self.instance_id);
        let expires_at_ms = drained_local_membership(row, membership.now_ms)?;
        tracing::info!(target: "layer2_core::agent_ownership::coordinator::custody", parent: None,
            stage = "confirmed_membership_drain",
            store_time_ms = membership.now_ms,
            expires_at_ms,
            "Member drain confirmed");
        Ok(())
    }

    /// Confirm placement withdrawal, then settle admitted owner writes.
    pub async fn prepare_drain(&self, until: Instant) -> Result<(), OwnershipError> {
        self.confirm_draining(until).await?;
        self.quiesce_drain(until).await
    }

    /// Confirm durable expiry after local admission and renewal have stopped.
    pub async fn confirm_expired_membership(&self, until: Instant) -> Result<(), OwnershipError> {
        if !self.is_draining() || !self.membership_expired() {
            return Err(OwnershipError::Stale);
        }
        retirement::within(until, async {
            while !retirement::stage(until, self.store.member_expiry_confirmed(&self.instance_id))
                .await?
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Ok(())
        })
        .await
    }

    /// Join acquisitions and renewals after confirming placement withdrawal.
    pub async fn quiesce_drain(&self, until: Instant) -> Result<(), OwnershipError> {
        if !self.is_draining() {
            return Err(OwnershipError::Stale);
        }
        // Keep time for local work and known exact-token releases even when
        // an acquisition's store reply is still unresolved.
        let custody_until =
            until.min(Instant::now() + Duration::from_millis(3 * STORE_DEADLINE_MS));
        let _maintenance =
            retirement::within(custody_until, async { Ok(self.retry.lock().await) }).await?;
        let _admission =
            retirement::within(custody_until, async { Ok(self.acquisition.write().await) }).await?;
        let acquisitions = self.finish_acquisitions(custody_until, false).await;
        let renewals = stream::iter(self.owned().await)
            .map(|authority| async move { authority.join_renewal_until(custody_until).await })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        let mut error = None;
        for result in std::iter::once(acquisitions).chain(renewals) {
            if let Err(reason) = result {
                error = Some(retain_custody_error(error, reason));
            }
        }
        error.map_or(Ok(()), Err)
    }

    // formal: core — Settle exact writes under the existing locks and select the final outcome from the real pending acquisitions and observed error. | agent_ownership::coordinator_lifecycle::acquisition_finish
    async fn finish_acquisitions(
        &self,
        until: Instant,
        skip_busy_agents: bool,
    ) -> Result<(), OwnershipError> {
        let mut guards = Vec::new();
        let operations: Vec<_> = self
            .owned
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(id, slot)| {
                let operation = slot.acquisition.as_ref()?;
                if skip_busy_agents {
                    let guard = self.agent_acquisitions.try_lock(id)?;
                    guards.push(guard);
                }
                Some((id.clone(), slot.authority.clone(), operation.clone()))
            })
            .collect();
        let results = stream::iter(operations)
            .map(|(id, authority, operation)| async move {
                let result = async {
                    let outcome = operation.join_until(until).await?;
                    // Normal maintenance can observe a confirmed grant before the
                    // next request. Drain may only settle the outstanding write.
                    let publish = late_grant_read_needed(skip_busy_agents, &authority)
                        && self
                            .confirm_late_grant(&id, &operation, &outcome, until)
                            .await;
                    self.reconcile_acquisition(&id, outcome, until)
                        .await
                        .map(|outcome| (outcome, publish))
                }
                .await;
                (id, authority, operation, result)
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        let mut error = None;
        for (id, authority, operation, result) in results {
            let (outcome, publish) = match result {
                Ok(outcome) => outcome,
                Err(reason) => {
                    error = Some(retain_custody_error(error, reason));
                    continue;
                }
            };
            let mut completion = match &authority {
                Some(authority) => {
                    match retirement::within(until, async { Ok(authority.cleanup.lock().await) })
                        .await
                    {
                        Ok(state) => Some(state),
                        Err(reason) => {
                            error = Some(retain_custody_error(error, reason));
                            continue;
                        }
                    }
                }
                None => None,
            };
            if let Err(reason) = self.join_replaced_renewal(&id, &outcome, until).await {
                error = Some(retain_custody_error(error, reason));
                continue;
            }
            if let Err(reason) =
                self.apply_acquisition(&id, &operation, outcome, completion.as_deref_mut(), publish)
            {
                error = Some(retain_custody_error(error, reason));
            }
        }
        drop(guards);
        let mode = acquisition_finish_mode(skip_busy_agents);
        let remaining = match mode {
            AcquisitionFinishMode::Poll => false,
            AcquisitionFinishMode::Drain => self
                .owned
                .lock()
                .unwrap()
                .values()
                .any(|slot| slot.acquisition.is_some()),
        };
        match acquisition_finish(mode, remaining, error) {
            AcquisitionFinish::Complete => Ok(()),
            AcquisitionFinish::Failed(error) => Err(error),
            AcquisitionFinish::Unresolved => Err(unresolved()),
        }
    }

    /// Observe termination of every introduced write task even after drain was
    /// incomplete. This never converts an uncertain durable result to success.
    // formal: blocked — Join the retained Tokio tasks and apply retain_custody_error to their results. | lifecycle_transition::custody_keeps_late_grants_and_error_priority
    pub async fn abort_operations_until(&self, until: Instant) -> Result<(), OwnershipError> {
        let operations: Vec<_> = self
            .owned
            .lock()
            .unwrap()
            .values()
            .filter_map(|slot| slot.acquisition.clone())
            .collect();
        let acquisitions = stream::iter(operations)
            .map(|operation| async move { operation.abort_until(until).await })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        let renewals = stream::iter(self.owned().await)
            .map(|authority| async move { authority.abort_renewal_until(until).await })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        let mut error = None;
        for result in acquisitions.into_iter().chain(renewals) {
            if let Err(reason) = result {
                error = Some(retain_custody_error(error, reason));
            }
        }
        error.map_or(Ok(()), Err)
    }
}
