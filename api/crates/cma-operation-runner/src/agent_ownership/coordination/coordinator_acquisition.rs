use super::*;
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
    renewal_lifetime_ms, same_owner, AcquiredCustody, AcquisitionPlacement,
    AcquisitionPublication, AcquisitionPublicationObservations, AcquisitionRefusal,
};

impl OwnershipCoordinator {
    pub(super) async fn acquire_contained(
        &self,
        id: &AgentId,
        target: Option<&AgentPlacementTarget>,
        wait_for_publication: bool,
        observed: Option<&OwnershipToken>,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if !self.is_ready() {
            acquisition_refused("coordinator_not_ready");
            return Err(OwnershipError::Stale);
        }
        if let Some(authority) = self.local(id).await {
            return Self::match_acquired_parent(authority, target);
        }
        let until = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        let (_agent_lock, joined) = match self.agent_acquisitions.try_lock(id) {
            Some(lock) => (lock, false),
            None if wait_for_publication => {
                let Ok(lock) =
                    tokio::time::timeout_at(until, self.agent_acquisitions.lock(id)).await
                else {
                    return Ok(None);
                };
                if observed.is_none() && !self.is_ready() {
                    return Ok(None);
                }
                (lock, true)
            }
            None => {
                acquisition_refused("agent_acquisition_busy");
                return Ok(None);
            }
        };
        let Ok(_admission) = self.acquisition.try_read() else {
            acquisition_refused("acquisition_admission_busy");
            return Ok(None);
        };
        if !self.is_ready() {
            acquisition_refused("coordinator_not_ready_after_lock");
            return Err(OwnershipError::Stale);
        }
        let (old, existing) = self
            .owned
            .lock()
            .unwrap()
            .get(id)
            .map(|slot| (slot.authority.clone(), slot.acquisition.clone()))
            .unwrap_or_default();
        if let Some(old) = &old {
            if let Some(error) = old.settlement_error() {
                acquisition_refused("retained_settlement_failed");
                return Err(error);
            }
            if old.is_current() {
                return Self::match_acquired_parent(old.clone(), target);
            }
            if !old.retirement_pending() {
                acquisition_refused("retained_authority_stale");
                return Err(OwnershipError::Stale);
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
            if target.is_some_and(|target| {
                !Self::matches_captured_placement(target, operation.placement_target())
            }) {
                return Ok(None);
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
        if joined {
            return Ok(None);
        }
        if self.skipped_heartbeats.load(Ordering::Acquire) > 0 {
            acquisition_refused("heartbeat_skipped");
            return Ok(None);
        }
        if completion
            .as_ref()
            .is_some_and(|state| !state.local_quiescent)
        {
            acquisition_refused("receiver_not_quiescent");
            return Ok(None);
        }
        if self.cleanup_pacing.deferred(id) {
            acquisition_refused("receiver_cleanup_deferred");
            return Ok(None);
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

    pub(super) fn start_acquisition_for(
        &self,
        id: &AgentId,
        old: Option<&Arc<Authority>>,
        target: Option<&AgentPlacementTarget>,
    ) -> Option<Arc<LeaseWrite>> {
        let mut owned = self.owned.lock().unwrap();
        let member_until = self.member_deadline.lock().unwrap();
        let refusal = if Instant::now() >= *member_until {
            Some("member_deadline")
        } else if self.is_draining() {
            Some("coordinator_draining")
        } else if *self.failed.borrow() {
            Some("coordinator_failed")
        } else if self.dependency_hold.load(Ordering::Acquire) {
            Some("dependency_hold")
        } else if self.skipped_heartbeats.load(Ordering::Acquire) > 0 {
            Some("heartbeat_skipped")
        } else {
            None
        };
        if let Some(refusal) = refusal {
            acquisition_refused(refusal);
            return None;
        }
        if let Some(old) = old {
            if owned.get(id).is_none_or(|slot| !slot.owns(old)) {
                acquisition_refused("retained_slot_changed");
                return None;
            }
        } else if !owned.contains_key(id) && owned.len() >= self.capacity {
            acquisition_refused("owner_capacity");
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

    pub(super) async fn join_acquisition(
        &self,
        id: &AgentId,
        operation: &Arc<LeaseWrite>,
        completion: Option<&mut CleanupState>,
        may_publish: bool,
        observed: Option<&OwnershipToken>,
        until: Instant,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        let outcome = match operation.join_until(until).await {
            Ok(outcome) => outcome,
            Err(OwnershipError::Unavailable(_)) if self.contains_failures() => {
                if may_publish && completion.is_none() {
                    operation
                        .acquisition_wait_timed_out
                        .store(true, Ordering::Release);
                }
                acquisition_refused("acquisition_wait_unavailable");
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        // Only a timed-out first waiter leaves a grant eligible for readback.
        // Cancellation retains custody for cleanup. Never extend the original deadline.
        let may_publish = may_publish
            || match observed {
                Some(token) => matches!(
                    &outcome,
                    WriteOutcome::Acquired { lease: Some(lease), .. }
                        if same_owner(lease.token.identity(), token.identity())
                ),
                None => {
                    completion.is_none()
                        && self
                            .confirm_late_grant(id, operation, &outcome, until)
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
