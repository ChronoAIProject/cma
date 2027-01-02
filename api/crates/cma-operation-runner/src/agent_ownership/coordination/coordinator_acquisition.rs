use super::*;
use crate::agent_ownership::acquire_rules::{
    acquisition_needs_a_serving_member, acquisition_wait, agent_turn, fresh_acquisition,
    grant_publication, retained_owner, slot_refusal, start_refusal, wait_allows_readback,
    waiter_goes_on, AcquisitionWait, AgentTurn, FreshAcquisition, GrantPublication, RetainedOwner,
};
use crate::agent_ownership::coordination::{
    authority::CleanupState,
    lease_operation::{
        acquisition_needs_reconciliation, acquisition_settlement, replacement_acquisition,
        settled_acquisition_epoch, supersede_acquisition_receiver, unissued_acquisition,
        AcquisitionSettlement, LeaseWrite, ReplacementAcquisition, UnissuedAcquisition, WriteOutcome,
    },
    receiver_diagnostics::acquisition_refused,
    PROTOCOL_VERSION,
};
use crate::ownership::{
    acquired_custody, acquisition_identity_matches, acquisition_is_newer,
    acquisition_placement_matches, next_acquisition_publication, late_acquisition_readback_matches,
    renewal_lifetime_ms, AcquiredCustody, AcquisitionPlacement,
    AcquisitionPublication, AcquisitionPublicationObservations, AcquisitionRefusal,
};

impl OwnershipCoordinator {
    // formal: core — Take the turn of the Agent, reuse a current owner, and start or join its write only after every gate. | tokio clock, locks and store port | Each lock is held until the request ends. | agent_ownership::acquire_rules::fresh_acquisition
    pub(super) async fn acquire_contained(
        &self,
        id: &AgentId,
        target: Option<&AgentPlacementTarget>,
        wait_for_publication: bool,
        observed: Option<&OwnershipToken>,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if let Err(error) = acquisition_needs_a_serving_member(self.is_ready()) {
            acquisition_refused("coordinator_not_ready");
            return Err(error);
        }
        if let Some(authority) = self.local(id).await {
            return Self::match_acquired_parent(authority, target);
        }
        let until = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        let free = self.agent_acquisitions.try_lock(id);
        let turn = agent_turn(free.is_some(), wait_for_publication);
        let (_agent_lock, waited) = match turn {
            AgentTurn::Taken => (free, false),
            AgentTurn::Wait => {
                let turn = self.agent_acquisitions.lock(id);
                let Ok(lock) = tokio::time::timeout_at(until, turn).await else {
                    return Ok(None);
                };
                // A request for a known owner is judged by that owner below.
                let ready = observed.is_none().then(|| self.is_ready());
                if !waiter_goes_on(ready) {
                    return Ok(None);
                }
                (Some(lock), true)
            }
            AgentTurn::Refuse => {
                acquisition_refused("agent_acquisition_busy");
                return Ok(None);
            }
        };
        let Ok(_admission) = self.acquisition.try_read() else {
            acquisition_refused("acquisition_admission_busy");
            return Ok(None);
        };
        if let Err(error) = acquisition_needs_a_serving_member(self.is_ready()) {
            acquisition_refused("coordinator_not_ready_after_lock");
            return Err(error);
        }
        let (old, existing) = {
            let owned = self.owned.lock().unwrap();
            let slot = owned.get(id);
            slot.map(|slot| (slot.authority.clone(), slot.acquisition.clone()))
                .unwrap_or_default()
        };
        if let Some(old) = &old {
            if let Some(error) = old.settlement_error() {
                acquisition_refused("retained_settlement_failed");
                return Err(error);
            }
            // Both reads may record an expiry. The second one follows only a stale owner.
            let current = old.is_current();
            let retiring = (!current).then(|| old.retirement_pending());
            match retained_owner(current, retiring) {
                RetainedOwner::Reuse => {
                    return Self::match_acquired_parent(Arc::clone(old), target);
                }
                RetainedOwner::Replace => {}
                RetainedOwner::Refuse => {
                    acquisition_refused("retained_authority_stale");
                    return Err(OwnershipError::Stale);
                }
            }
        }
        let mut completion = match &old {
            Some(old) => match old.cleanup.try_lock() {
                Ok(state) => Some(state),
                Err(_) => {
                    acquisition_refused("receiver_cleanup_busy");
                    return Ok(None);
                }
            },
            None => None,
        };
        if let Some(operation) = existing {
            if let Some(target) = target {
                let captured = operation.placement_target();
                if !Self::matches_captured_placement(target, captured) {
                    return Ok(None);
                }
            }
            return self
                .join_acquisition(
                    id,
                    &operation,
                    completion.as_deref_mut(),
                    false,
                    observed,
                    until,
                )
                .await;
        }
        let skipped = self.skipped_heartbeats.load(Ordering::Acquire);
        let quiescent = match &completion {
            Some(state) => state.local_quiescent,
            None => true,
        };
        let mut fresh = fresh_acquisition(waited, skipped, quiescent, None);
        if matches!(fresh, FreshAcquisition::AskDeferral) {
            // This read can remove expired history, so it comes after every other gate.
            let deferred = self.cleanup_pacing.deferred(id);
            fresh = fresh_acquisition(waited, skipped, quiescent, Some(deferred));
        }
        match fresh {
            FreshAcquisition::Start => {}
            FreshAcquisition::Refuse(reason) => {
                acquisition_refused(reason);
                return Ok(None);
            }
            FreshAcquisition::Leave | FreshAcquisition::AskDeferral => return Ok(None),
        }
        let Some(operation) = self.start_acquisition_for(id, old.as_ref(), target) else {
            return Ok(None);
        };
        self.join_acquisition(id, &operation, completion.as_deref_mut(), true, None, until)
            .await
    }

    // formal: core — Borrow the Agent and Sandbox identifiers carried by the canonical placement records. | ownership::acquisition_placement_matches
    pub(super) fn matches_captured_placement(
        requested: &AgentPlacementTarget,
        captured: Option<&AgentPlacementTarget>,
    ) -> bool {
        let requested = AcquisitionPlacement {
            agent: &requested.agent_id,
            sandbox: &requested.sandbox_id,
        };
        let captured = captured.map(|placement| AcquisitionPlacement {
            agent: &placement.agent_id,
            sandbox: &placement.sandbox_id,
        });
        acquisition_placement_matches(requested, captured)
    }

    // formal: core — A scoped request needs the proved exact placement before returning the retained Arc. | ownership::acquisition_placement_matches
    pub(super) fn match_acquired_parent(
        authority: Arc<Authority>,
        target: Option<&AgentPlacementTarget>,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if let Some(target) = target {
            let captured = authority.placement_target();
            if !Self::matches_captured_placement(target, captured) {
                return Err(OwnershipError::Stale);
            }
        }
        Ok(Some(authority))
    }

    #[cfg(test)]
    pub(super) fn start_acquisition(
        &self,
        id: &AgentId,
        old: Option<&Arc<Authority>>,
    ) -> Option<Arc<LeaseWrite>> {
        self.start_acquisition_for(id, old, None)
    }

    // formal: core — Sample the member lease and the flags under the locks, then keep the custody before the write starts. | tokio clock and watch | Both locks are held until the write is kept. | agent_ownership::acquire_rules::start_refusal
    pub(super) fn start_acquisition_for(
        &self,
        id: &AgentId,
        old: Option<&Arc<Authority>>,
        target: Option<&AgentPlacementTarget>,
    ) -> Option<Arc<LeaseWrite>> {
        let mut owned = self.owned.lock().unwrap();
        let member_until = self.member_deadline.lock().unwrap();
        let member_ns = remaining_ns(*member_until, Instant::now());
        let draining = self.is_draining();
        let failed = *self.failed.borrow();
        let held = self.dependency_hold.load(Ordering::Acquire);
        let skipped = self.skipped_heartbeats.load(Ordering::Acquire);
        if let Some(refusal) = start_refusal(member_ns, draining, failed, held, skipped) {
            acquisition_refused(refusal);
            return None;
        }
        let holds_old = old.map(|old| owned.get(id).is_some_and(|slot| slot.owns(old)));
        let known = owned.contains_key(id);
        if let Some(refusal) = slot_refusal(holds_old, known, owned.len(), self.capacity) {
            acquisition_refused(refusal);
            return None;
        }
        // Keep custody before the store task can issue a write.
        let slot = owned.entry(id.clone()).or_default();
        let operation = LeaseWrite::acquisition(
            self.store.clone(),
            id.clone(),
            self.instance_id.clone(),
            target.cloned(),
        );
        slot.acquisition = Some(operation.clone());
        Some(operation)
    }

    // formal: core — Wait for the write, keep a contained outage, and settle the outcome after the decision to publish. | tokio clock and store port | The original deadline is never extended. | agent_ownership::acquire_rules::grant_publication
    pub(super) async fn join_acquisition(
        &self,
        id: &AgentId,
        operation: &Arc<LeaseWrite>,
        completion: Option<&mut CleanupState>,
        may_publish: bool,
        observed: Option<&OwnershipToken>,
        until: Instant,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        let receiver_held = completion.is_some();
        let joined = operation.join_until(until).await;
        let outcome = match acquisition_wait(joined, self.contains_failures()) {
            AcquisitionWait::Settled(outcome) => outcome,
            AcquisitionWait::Keep => {
                if wait_allows_readback(may_publish, receiver_held) {
                    operation
                        .acquisition_wait_timed_out
                        .store(true, Ordering::Release);
                }
                acquisition_refused("acquisition_wait_unavailable");
                return Ok(None);
            }
            AcquisitionWait::Refuse(error) => return Err(error),
        };
        // Only a timed-out first waiter leaves a grant eligible for readback.
        // Cancellation retains custody for cleanup. Never extend the original deadline.
        let granted = match &outcome {
            WriteOutcome::Acquired {
                lease: Some(lease), ..
            } => Some(lease.token.identity()),
            _ => None,
        };
        let named = observed.map(|token| token.identity());
        let may_publish = match grant_publication(may_publish, named, granted, receiver_held) {
            GrantPublication::Publish => true,
            GrantPublication::Withhold => false,
            GrantPublication::ReadBack => {
                let operation: &LeaseWrite = operation;
                self.confirm_late_grant(id, operation, &outcome, until)
                    .await
            }
        };
        // A waiter may run out of time without dropping the store task. Only
        // reconcile an uncertain result after that task has actually stopped.
        let outcome = self.reconcile_acquisition(id, outcome, until).await?;
        self.join_replaced_renewal(id, &outcome, until).await?;
        self.apply_acquisition(id, operation, outcome, completion, may_publish)
    }

    // formal: core — Keep the timeout and readiness gates before the Store read and check the exact original owner and expiry against that readback. | ownership::late_acquisition_readback_matches
    pub(super) async fn confirm_late_grant(
        &self,
        id: &AgentId,
        operation: &LeaseWrite,
        outcome: &WriteOutcome,
        until: Instant,
    ) -> bool {
        let WriteOutcome::Acquired {
            lease: Some(lease), ..
        } = outcome
        else {
            return false;
        };
        if !operation.acquisition_wait_timed_out.load(Ordering::Acquire) || !self.is_ready() {
            return false;
        }
        let observed = match tokio::time::timeout_at(until, self.store.owner(id)).await {
            Ok(Ok(receipt)) => receipt,
            _ => None,
        };
        late_acquisition_readback_matches(
            (lease.token.identity(), lease.expires_at_ms),
            observed
                .as_ref()
                .map(|current| (current.token.identity(), current.expires_at_ms)),
        )
    }

    // formal: core — Only an uncertain receipt permits the Store owner read. Preserve all other receipts. | agent_ownership::lease_operation::acquisition_needs_reconciliation
    pub(super) async fn reconcile_acquisition(
        &self,
        id: &AgentId,
        outcome: WriteOutcome,
        until: Instant,
    ) -> Result<WriteOutcome, OwnershipError> {
        if acquisition_needs_reconciliation(&outcome) {
            let token = retirement::stage(
                until,
                self.store.reconcile_acquisition(id, &self.instance_id),
            )
            .await?;
            Ok(WriteOutcome::ReconciledAcquisition(token))
        } else {
            Ok(outcome)
        }
    }

    // formal: core — Validate the exact acquired or reconciled evidence and checked newer epoch before aborting the retained Tokio write. | agent_ownership::lease_operation::replacement_acquisition
    pub(super) async fn join_replaced_renewal(
        &self,
        id: &AgentId,
        outcome: &WriteOutcome,
        until: Instant,
    ) -> Result<(), OwnershipError> {
        let token = match replacement_acquisition(outcome) {
            Some(ReplacementAcquisition::Granted {
                lease,
                started,
                now_ms,
            }) => {
                self.acquired_deadline(id, lease, *started, now_ms)?;
                &lease.token
            }
            Some(ReplacementAcquisition::Reconciled(token)) => {
                self.validate_acquisition_token(id, token)?;
                token
            }
            None => return Ok(()),
        };
        let old = {
            let slots = self.owned.lock().unwrap();
            std::collections::BTreeMap::get(&*slots, id).and_then(|slot| slot.authority.clone())
        };
        let Some(old) = old else {
            return Ok(());
        };
        if acquisition_is_newer(token.epoch, old.token.epoch) {
            // The validated higher epoch fences any old write. Observe the
            // actual task's termination before removing its custody slot.
            old.abort_renewal_until(until).await?;
        }
        Ok(())
    }

    // formal: blocked — The coordinator projects the exact token and applies the signed lifetime through Tokio Instant. | delayed_acquisition_cannot_publish_with_lost_membership_or_wrong_identity
    fn acquired_deadline(
        &self,
        id: &AgentId,
        lease: &OwnershipLease,
        started: Instant,
        now_ms: i64,
    ) -> Result<Instant, OwnershipError> {
        self.validate_acquisition_token(id, &lease.token)?;
        let duration = renewal_lifetime_ms(now_ms, lease.expires_at_ms).ok_or_else(|| {
            OwnershipError::Invalid("acquisition returned an invalid duration".into())
        })?;
        started
            .checked_add(Duration::from_millis(duration))
            .ok_or_else(|| OwnershipError::Invalid("acquisition duration overflow".into()))
    }

    // formal: blocked — Borrow the legacy AgentId and token and map the proved match to the store error. | delayed_acquisition_cannot_publish_with_lost_membership_or_wrong_identity
    fn validate_acquisition_token(
        &self,
        id: &AgentId,
        token: &OwnershipToken,
    ) -> Result<(), OwnershipError> {
        if !acquisition_identity_matches(
            id.as_str(),
            &self.instance_id,
            PROTOCOL_VERSION,
            token.identity(),
        ) {
            Err(OwnershipError::Invalid(
                "acquisition returned an invalid token".into(),
            ))
        } else {
            Ok(())
        }
    }

    // formal: blocked — Compare the retained Arc under the slot lock and execute acquisition_settlement, unissued_acquisition and next_acquisition_publication with the live clock and watch samples. | acquired_grant_is_retained_for_each_publication_refusal
    pub(super) fn apply_acquisition(
        &self,
        id: &AgentId,
        operation: &Arc<LeaseWrite>,
        outcome: WriteOutcome,
        completion: Option<&mut CleanupState>,
        may_publish: bool,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        let mut owned = self.owned.lock().unwrap();
        let slot = owned
            .get_mut(id)
            .filter(|slot| {
                slot.acquisition
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, operation))
            })
            .ok_or(OwnershipError::Stale)?;
        let receiver = completion.as_ref().map(|state| state.settlement);
        let retained_epoch = slot.authority.as_ref().map(|old| old.token.epoch);
        let settlement = acquisition_settlement(outcome, retained_epoch.is_some(), receiver.flatten());
        let (token, until) = match settlement {
            AcquisitionSettlement::Granted { started, now_ms, lease } => {
                let until = self.acquired_deadline(id, &lease, started, now_ms)?;
                (lease.token, Some(until))
            }
            AcquisitionSettlement::Reconciled(token) => (token, None),
            AcquisitionSettlement::NoOwner { remove_slot } => {
                acquisition_refused("store_returned_no_owner");
                slot.acquisition = None;
                if remove_slot {
                    owned.remove(id);
                }
                return Ok(None);
            }
            AcquisitionSettlement::NotIssued { error, remove_slot } => {
                slot.acquisition = None;
                if remove_slot {
                    owned.remove(id);
                }
                // Withdrawal still owns any earlier authority in the slot.
                let disposition = match unissued_acquisition(&error, self.policy, may_publish, None) {
                    UnissuedAcquisition::SampleDraining => {
                        unissued_acquisition(
                            &error, self.policy, may_publish, Some(self.is_draining()),
                        )
                    }
                    settled => settled,
                };
                return match disposition {
                    UnissuedAcquisition::IgnoreDraining => Ok(None),
                    UnissuedAcquisition::LogContained => {
                        acquisition_refused("acquisition_not_issued");
                        Ok(None)
                    }
                    UnissuedAcquisition::ReturnError | UnissuedAcquisition::SampleDraining => {
                        Err(error)
                    }
                };
            }
            AcquisitionSettlement::Uncertain(error) => return Err(error),
            AcquisitionSettlement::WrongOperation => {
                return Err(OwnershipError::Invalid(
                    "acquisition returned another operation".into(),
                ))
            }
        };
        let receiver_epoch = settled_acquisition_epoch(receiver.flatten());
        match acquired_custody(token.epoch, retained_epoch, receiver_epoch) {
            AcquiredCustody::KeepRetained => {
                acquisition_refused("store_returned_retained_epoch");
                slot.acquisition = None;
                return Ok(None);
            }
            AcquiredCustody::RemoveSuperseded => {
                acquisition_refused("receiver_superseded");
                owned.remove(id);
                return Ok(None);
            }
            AcquiredCustody::Continue => (),
        }
        let member_until = self.member_deadline.lock().unwrap();
        let mut facts = AcquisitionPublicationObservations {
            allowed: may_publish,
            owner_remaining_ns: None,
            member_remaining_ns: None,
            draining: None,
            failed: None,
            dependency_held: None,
            skipped_heartbeats: None,
        };
        let publish_until = loop {
            match next_acquisition_publication(until, facts) {
                AcquisitionPublication::SampleOwner(deadline) => {
                    facts.owner_remaining_ns =
                        Some(super::super::remaining_ns(deadline, Instant::now()));
                }
                AcquisitionPublication::SampleMember => {
                    facts.member_remaining_ns =
                        Some(super::super::remaining_ns(*member_until, Instant::now()));
                }
                AcquisitionPublication::SampleDraining => facts.draining = Some(self.is_draining()),
                AcquisitionPublication::SampleFailure => facts.failed = Some(*self.failed.borrow()),
                AcquisitionPublication::SampleDependency => {
                    facts.dependency_held = Some(self.dependency_hold.load(Ordering::Acquire));
                }
                AcquisitionPublication::SampleHeartbeats => {
                    facts.skipped_heartbeats = Some(self.skipped_heartbeats.load(Ordering::Acquire));
                }
                AcquisitionPublication::Publish(until) => break Some(until),
                AcquisitionPublication::Refuse(reason) => {
                    acquisition_refused(match reason {
                        AcquisitionRefusal::UnconfirmedDeadline => "publication_deadline_unconfirmed",
                        AcquisitionRefusal::PublicationDisabled => "publication_not_allowed",
                        AcquisitionRefusal::OwnerExpired => "publication_owner_deadline",
                        AcquisitionRefusal::MemberExpired => "publication_member_deadline",
                        AcquisitionRefusal::Draining => "publication_draining",
                        AcquisitionRefusal::CoordinatorFailed => "publication_coordinator_failed",
                        AcquisitionRefusal::DependencyHeld => "publication_dependency_hold",
                        AcquisitionRefusal::HeartbeatSkipped => "publication_heartbeat_skipped",
                    });
                    break None;
                }
            }
        };
        let epoch = token.epoch;
        let authority = if let Some(until) = publish_until {
            Authority::with_store_policy(
                token,
                until,
                self.store.clone(),
                self.policy,
                Some(self.member_deadline.clone()),
            )
        } else {
            Authority::unpublished(token, self.store.clone(), self.policy)
        };
        if let Some(target) = operation.placement_target() {
            let _ = authority.placement_target.set(target.clone());
        }
        let mut superseded = None;
        if let Some(state) = completion {
            if let Some(settlement) = supersede_acquisition_receiver(receiver, epoch) {
                state.settlement = Some(settlement);
                superseded = slot.authority.as_ref().map(|old| (old.clone(), settlement));
            }
            self.cleanup_pacing.receiver_cleanup_completed(id);
        }
        slot.authority = Some(authority.clone());
        slot.acquisition = None;
        let published = publish_until.map(|_| authority);
        drop(member_until);
        drop(owned);
        if let Some((old, settlement)) = superseded {
            old.log_ownership_cleanup_completed(settlement);
        }
        if published.is_some() {
            self.notify_ownership_change(id);
        }
        Ok(published)
    }
}

#[cfg(test)]
#[path = "coordinator_acquisition_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "acquisition_refusal_tests.rs"]
mod refusal_tests;
