use super::*;
use crate::agent_ownership::coordination::{
    authority::CleanupState, RetirementIntent, Settlement, PROTOCOL_VERSION,
};
use crate::agent_ownership::local_custody_rules::{
    retirement_end, shutdown_may_settle, RetirementEnd,
};
use crate::agent_ownership::settlement_rules::{
    recovery_wake_is_due, release_admission, successor_read_end, successor_read_is_due,
    SuccessorRead,
};
use crate::ownership::{
    retirement_completion, retirement_entry, successor_observation, RetirementEntry,
    RetirementSlotAction, SuccessorObservation,
};
use cma_sandbox_adapter::owner_protocol::ReceiverPauseLookup;
use std::future::Future;

const ATTEMPT_BUDGET: Duration = Duration::from_secs(6);
const STAGE_BUDGET: Duration = Duration::from_secs(2);

impl OwnershipCoordinator {
    // formal: core — Join local work, look for a successor, settle the receivers and release the owner under the cleanup lock. | tokio clock and store port | Every stage has its own cutoff. | agent_ownership::settlement_rules::successor_read_end
    pub(super) async fn settle_retirement<F>(
        &self,
        authority: &Arc<Authority>,
        revoke: F,
        until: Instant,
    ) -> Result<Settlement, OwnershipError>
    where
        F: Future<Output = Result<(), OwnershipError>>,
    {
        let mut state = within(until, async { Ok(authority.cleanup.lock().await) }).await?;
        let owns_slot = state.settlement.is_none() && self.exact_slot(authority).await;
        match retirement_entry(state.settlement, owns_slot) {
            RetirementEntry::Replay(settlement) => return Ok(settlement),
            RetirementEntry::Refuse => return Err(OwnershipError::Stale),
            RetirementEntry::Proceed => {}
        }
        if !state.local_quiescent {
            stage(until, authority.join_local_work()).await?;
            state.local_quiescent = true;
        }
        // A receiver that always times out must not starve the independent
        // newer-owner proof. This opportunity survives a dropped attempt.
        let draining = self.is_draining();
        let receiver_failed = authority.settlement_error().is_some();
        if successor_read_is_due(state.observe_next, draining, receiver_failed) {
            state.observe_next = false;
            let observation_until = until.min(Instant::now() + STAGE_BUDGET);
            let read = within(observation_until, async {
                let proof = self.observe_successor(authority).await?;
                let mut renewal_ended = false;
                if proof.is_some() {
                    authority.abort_renewal_until(observation_until).await?;
                    renewal_ended = true;
                }
                Ok((proof, renewal_ended))
            })
            .await;
            match successor_read_end(read) {
                SuccessorRead::Finish(settlement) => {
                    self.complete_retirement(authority, &mut state, settlement)
                        .await;
                    return Ok(settlement);
                }
                SuccessorRead::FallBack => (),
                SuccessorRead::Refuse(error) => return Err(error),
            }
        }
        state.observe_next = true;
        stage(until, revoke)
            .await
            .map_err(|error| authority.retain_settlement_error(error))?;
        release_admission(authority.settlement_error())?;
        let release_until = until.min(Instant::now() + STAGE_BUDGET);
        within(release_until, async {
            authority.join_renewal_until(release_until).await?;
            self.store.release(&authority.token).await
        })
        .await?;
        self.complete_retirement(authority, &mut state, Settlement::Released)
            .await;
        Ok(Settlement::Released)
    }

    // formal: core — Settle one authority at shutdown without pause proofs. | agent_ownership::local_custody_rules::shutdown_may_settle
    pub async fn drain_authority_until(
        &self,
        authority: &Arc<Authority>,
        until: Instant,
    ) -> Result<Settlement, OwnershipError> {
        self.drain_authority_with_pauses_until(authority, None, until)
            .await
    }

    // formal: core — Revoke the authority after the drain started and settle it before the earlier cutoff. | tokio clock | The attempt keeps its fixed budget. | agent_ownership::local_custody_rules::shutdown_may_settle
    pub async fn drain_authority_with_pauses_until(
        &self,
        authority: &Arc<Authority>,
        pauses: Option<&dyn ReceiverPauseLookup>,
        until: Instant,
    ) -> Result<Settlement, OwnershipError> {
        if !shutdown_may_settle(self.is_draining()) {
            return Err(OwnershipError::Stale);
        }
        // Shutdown may own generically fenced authorities as well as ordinary
        // retirements. It supplies no provenance for serving-time recovery.
        authority.revoke_for("manager_drain");
        let until = until.min(Instant::now() + ATTEMPT_BUDGET);
        let result = within(
            until,
            self.settle_retirement(
                authority,
                authority.settle_transports_for_shutdown(pauses.or_else(|| self.pause_lookup())),
                until,
            ),
        )
        .await;
        result.map_err(|error| authority.retain_settlement_error(error))
    }

    // formal: core — Fence the authority, take a cleanup slot and settle it in one bounded attempt. | tokio clock and semaphore | Without a slot or a due attempt nothing is settled. | agent_ownership::local_custody_rules::retirement_end
    pub async fn retirement_background(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<Option<Settlement>, OwnershipError> {
        authority.begin_retirement(RetirementIntent::Cooperative)?;
        let Ok(_slot) = self.cleanup_slots.try_acquire() else {
            return Ok(None);
        };
        let until = Instant::now() + ATTEMPT_BUDGET;
        let owner: &Authority = authority.as_ref();
        let Some(mut attempt) = self.cleanup_pacing.begin(owner) else {
            return Ok(None);
        };
        let result = within(
            until,
            self.settle_retirement(
                authority,
                authority.settle_transports_for_shutdown(self.pause_lookup()),
                until,
            ),
        )
        .await;
        let result = result.map_err(|error| authority.retain_settlement_error(error));
        match retirement_end(result) {
            RetirementEnd::Settled(settlement) => {
                attempt.confirmed();
                Ok(Some(settlement))
            }
            RetirementEnd::Pending(error) => {
                authority.log_retirement_pending(&error);
                Ok(None)
            }
            RetirementEnd::Refused(error) => Err(error),
        }
    }

    // formal: blocked — The async store read supplies the observed owner, then the runner validates its epoch and lease. | newer_observation_settles_without_ack_or_old_release_and_rejects_bad_identity
    async fn observe_successor(
        &self,
        authority: &Authority,
    ) -> Result<Option<Settlement>, OwnershipError> {
        let observed = self.store.owner(&authority.token.agent_id).await?;
        match successor_observation(
            authority.token.agent_id.as_str(),
            authority.token.epoch,
            PROTOCOL_VERSION,
            observed
                .as_ref()
                .map(|lease| (lease.token.identity(), lease.expires_at_ms)),
        ) {
            SuccessorObservation::Retain => Ok(None),
            SuccessorObservation::Invalid => Err(OwnershipError::Invalid(
                "invalid successor observation".into(),
            )),
            SuccessorObservation::Superseded(newer_epoch) => {
                Ok(Some(Settlement::Superseded { newer_epoch }))
            }
        }
    }

    // formal: core — Look up the slot of the Agent under the map lock and compare its authority. | agent_ownership::coordinator_slot::slot_retains_authority
    pub(super) async fn exact_slot(&self, authority: &Arc<Authority>) -> bool {
        let owned = self.owned.lock().unwrap();
        match owned.get(&authority.token.agent_id) {
            Some(slot) => slot.owns(authority),
            None => false,
        }
    }

    // formal: core — Apply the slot plan under the map lock, record the settlement and wake the member once. | tokio watch | Only the first settlement reaches this function. | agent_ownership::settlement_rules::recovery_wake_is_due
    pub(super) async fn complete_retirement(
        &self,
        authority: &Arc<Authority>,
        state: &mut CleanupState,
        settlement: Settlement,
    ) {
        let mut owned = self.owned.lock().unwrap();
        let id = &authority.token.agent_id;
        let pending_in_exact_slot = owned
            .get(id)
            .filter(|slot| slot.owns(authority))
            .map(|slot| slot.acquisition.is_some());
        let completion = retirement_completion(settlement, pending_in_exact_slot);
        match completion.slot {
            RetirementSlotAction::Preserve => {}
            RetirementSlotAction::ClearPacing => self.cleanup_pacing.receiver_cleanup_completed(id),
            RetirementSlotAction::ClearPacingAndRemove => {
                self.cleanup_pacing.receiver_cleanup_completed(id);
                owned.remove(id);
            }
        }
        state.settlement = Some(completion.settlement);
        drop(owned);
        // Only the first settlement reaches here. Retries return the cached result.
        authority.log_ownership_cleanup_completed(settlement);
        // A failed receiver can leave a running Turn with no new input to
        // trigger discovery. Only the first confirmed release can wake it.
        let cancelled = authority.receiver_cancelled();
        if recovery_wake_is_due(settlement, cancelled, self.is_ready()) {
            self.notify_ownership_change(&authority.token.agent_id);
        }
    }
}

// formal: core — Run one stage until its budget or the cutoff ends. | tokio clock | The earlier of both instants is the cutoff. | ownership::lease_span_is_live
pub(super) async fn stage<T>(
    until: Instant,
    operation: impl Future<Output = Result<T, OwnershipError>>,
) -> Result<T, OwnershipError> {
    within(until.min(Instant::now() + STAGE_BUDGET), operation).await
}

// formal: core — Start the operation only before the cutoff and stop it there. | tokio clock | The timer ends the operation at the cutoff. | ownership::lease_span_is_live
pub(super) async fn within<T>(
    until: Instant,
    operation: impl Future<Output = Result<T, OwnershipError>>,
) -> Result<T, OwnershipError> {
    if !lease_span_is_live(remaining_ns(until, Instant::now())) {
        return Err(deadline_exceeded());
    }
    tokio::time::timeout_at(until, operation)
        .await
        .map_err(|_| deadline_exceeded())?
}
