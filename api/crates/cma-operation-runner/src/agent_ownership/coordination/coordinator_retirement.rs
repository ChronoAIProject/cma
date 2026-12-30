use super::*;
use crate::agent_ownership::coordination::{
    authority::CleanupState, RetirementIntent, Settlement, PROTOCOL_VERSION,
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
    // formal: blocked — The cleanup lock and exact slot lookup supply the retirement entry plan, then the caller runs the bounded effects. | retirement_replays_only_the_original_authoritys_cached_settlement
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
        if state.observe_next || self.is_draining() || authority.settlement_error().is_some() {
            state.observe_next = false;
            let observation_until = until.min(Instant::now() + STAGE_BUDGET);
            match within(observation_until, async {
                let proof = self.observe_successor(authority).await?;
                if proof.is_some() {
                    authority.abort_renewal_until(observation_until).await?;
                }
                Ok(proof)
            })
            .await
            {
                Ok(Some(settlement)) => {
                    self.complete_retirement(authority, &mut state, settlement)
                        .await;
                    return Ok(settlement);
                }
                Ok(None) | Err(OwnershipError::Unavailable(_)) => (),
                Err(error) => return Err(error),
            }
        }
        state.observe_next = true;
        stage(until, revoke)
            .await
            .map_err(|error| authority.retain_settlement_error(error))?;
        if let Some(error) = authority.settlement_error() {
            return Err(error);
        }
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

    pub async fn drain_authority_until(
        &self,
        authority: &Arc<Authority>,
        until: Instant,
    ) -> Result<Settlement, OwnershipError> {
        self.drain_authority_with_pauses_until(authority, None, until)
            .await
    }

    pub async fn drain_authority_with_pauses_until(
        &self,
        authority: &Arc<Authority>,
        pauses: Option<&dyn ReceiverPauseLookup>,
        until: Instant,
    ) -> Result<Settlement, OwnershipError> {
        if !self.is_draining() {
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

    pub async fn retirement_background(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<Option<Settlement>, OwnershipError> {
        authority.begin_retirement(RetirementIntent::Cooperative)?;
        let Ok(_slot) = self.cleanup_slots.try_acquire() else {
            return Ok(None);
        };
        let until = Instant::now() + ATTEMPT_BUDGET;
        let Some(mut attempt) = self.cleanup_pacing.begin(authority.as_ref()) else {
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
        match result.map_err(|error| authority.retain_settlement_error(error)) {
            Ok(settlement) => {
                attempt.confirmed();
                Ok(Some(settlement))
            }
            Err(error @ OwnershipError::Unavailable(_)) => {
                authority.log_retirement_pending(&error);
                Ok(None)
            }
            Err(error) => Err(error),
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

    pub(super) async fn exact_slot(&self, authority: &Arc<Authority>) -> bool {
        self.owned
            .lock()
            .unwrap()
            .get(&authority.token.agent_id)
            .is_some_and(|slot| slot.owns(authority))
    }

    // formal: blocked — Sample exact slot and acquisition under the map lock, apply the plan, then publish diagnostics and recovery wake. | retirement_completion_retains_the_slot_of_a_pending_acquisition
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
        if settlement == Settlement::Released && authority.receiver_cancelled() && self.is_ready() {
            self.notify_ownership_change(&authority.token.agent_id);
        }
    }
}

pub(super) async fn stage<T>(
    until: Instant,
    operation: impl Future<Output = Result<T, OwnershipError>>,
) -> Result<T, OwnershipError> {
    within(until.min(Instant::now() + STAGE_BUDGET), operation).await
}

pub(super) async fn within<T>(
    until: Instant,
    operation: impl Future<Output = Result<T, OwnershipError>>,
) -> Result<T, OwnershipError> {
    if Instant::now() >= until {
        return Err(deadline_exceeded());
    }
    tokio::time::timeout_at(until, operation)
        .await
        .map_err(|_| deadline_exceeded())?
}
