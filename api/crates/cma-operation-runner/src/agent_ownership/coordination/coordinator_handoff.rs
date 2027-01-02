use super::*;
use crate::agent_ownership::cleanup_pacing::{
    background_handoff_error, BackgroundHandoffError,
};
use crate::agent_ownership::handoff_rules::{
    cleanup_stays_deferred, drain_handoff_is_admitted, handoff_ends_pacing, hold_is_lifted,
    holds_are_checked, legacy_cleanup_is_finished, legacy_slot_change,
    unconfirmed_retirement_may_end, LegacySlotChange,
};
use crate::ownership::{legacy_cancelled_successor, legacy_unconfirmed_may_forget};
use std::collections::BTreeSet;

impl OwnershipCoordinator {
    // formal: core — Settle the retirement when failures are contained, and otherwise hand the owner off on the legacy path. | tokio clock and store port | The cleanup lock admits one settlement at a time. | agent_ownership::coordinator_rules::failures_are_contained
    pub async fn handoff<F>(
        &self,
        authority: &Arc<Authority>,
        revoke_transport: F,
    ) -> Result<(), OwnershipError>
    where
        F: std::future::Future<Output = Result<(), OwnershipError>>,
    {
        if self.contains_failures() {
            authority.begin_retirement(super::super::RetirementIntent::Cooperative)?;
            let until = Instant::now() + Duration::from_secs(6);
            let result = retirement::within(
                until,
                self.settle_retirement(authority, revoke_transport, until),
            )
            .await
            .map(|_| ());
            return result.map_err(|error| authority.retain_settlement_error(error));
        }
        self.handoff_legacy(authority, bounded(revoke_transport))
            .await
    }

    /// Receiver shutdown can outlast one store operation. The caller's drain
    /// deadline covers the lock, receiver acknowledgement and fenced release.
    // formal: core — Hand the owner off within the deadline of the drain. | tokio clock and store port | The timer ends the handoff at the deadline. | agent_ownership::handoff_rules::drain_handoff_is_admitted
    pub async fn handoff_during_drain(
        &self,
        authority: &Arc<Authority>,
        revoke_transport: impl std::future::Future<Output = Result<(), OwnershipError>>,
        until: Instant,
    ) -> Result<(), OwnershipError> {
        if !drain_handoff_is_admitted(self.contains_failures(), self.is_draining()) {
            return Err(OwnershipError::Stale);
        }
        retirement::within(until, self.handoff_legacy(authority, revoke_transport)).await
    }

    // formal: core — Revoke the owner, settle its receivers, release it and only then forget it under the cleanup lock. | tokio clock and store port | Every earlier step ends the handoff with its error. | agent_ownership::handoff_rules::legacy_cleanup_is_finished
    async fn handoff_legacy(
        &self,
        authority: &Arc<Authority>,
        revoke_transport: impl std::future::Future<Output = Result<(), OwnershipError>>,
    ) -> Result<(), OwnershipError> {
        // Serialize exact-token retirement through receiver confirmation and
        // durable release. Cancellation leaves completion false for safe retry.
        let mut complete = authority.cleanup.lock().await;
        if legacy_cleanup_is_finished(complete.settlement, complete.legacy_forgotten) {
            return Ok(());
        }
        authority.retiring.store(true, Ordering::Release);
        authority.revoke_for("cooperative");
        // Do not shorten the lease until every receiving runtime's cleanup
        // obligation is settled. Delayed input/ACK packets may be in flight.
        revoke_transport.await?;
        // Cooperative cleanup also ends its retry episode. Old completion
        // must not clear observations belonging to a replacement authority.
        let owns_slot = {
            let owned = self.owned.lock().unwrap();
            let slot = owned.get(&authority.token.agent_id);
            slot.map(|slot| slot.owns(authority))
        };
        if handoff_ends_pacing(owns_slot) {
            self.cleanup_pacing
                .receiver_cleanup_completed(&authority.token.agent_id);
        }
        bounded(self.store.release(&authority.token)).await?;
        self.forget_legacy_authority(authority);
        complete.settlement = Some(super::super::Settlement::Released);
        authority.log_ownership_cleanup_completed(super::super::Settlement::Released);
        Ok(())
    }

    /// Drop only cancelled local custody after a successful durable observation
    /// proves a newer epoch replaced it. Absence may race an uncertain renewal,
    /// so it retains the cancelled token until ACK/release or a new acquisition.
    /// This never releases a lease or changes a replacement epoch.
    // formal: core — Check the original cancellation and cached settlement under the cleanup lock. Only the proved newer epoch from the Store clears the old authority. | ownership::legacy_cancelled_successor
    pub async fn forget_cancelled(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, OwnershipError> {
        if self.contains_failures() {
            return Ok(false);
        }
        if !authority.receiver_cancelled() {
            return Ok(false);
        }
        let mut complete = authority.cleanup.lock().await;
        if complete.settlement.is_some() || complete.legacy_forgotten {
            return Ok(true);
        }
        let owner = bounded(self.store.owner(&authority.token.agent_id)).await?;
        let Some(newer_epoch) = legacy_cancelled_successor(
            authority.token.epoch,
            owner.map(|lease| lease.token.epoch),
        ) else {
            return Ok(false);
        };
        self.forget_legacy_authority(authority);
        let settlement = super::super::Settlement::Superseded { newer_epoch };
        complete.settlement = Some(settlement);
        authority.log_ownership_cleanup_completed(settlement);
        Ok(true)
    }

    /// Preserve the receiver-only policy's existing expiry handling. The
    /// combined policy always retains its epoch floor until proved settlement.
    // formal: core — Preserve legacy retirement admission and cached settlement. After the Store read, apply the proved exact-owner decision before clearing the local slot. | store port and settlement lock | The Store is read only for a retirement that may still end here. Also decided by agent_ownership::handoff_rules::unconfirmed_retirement_may_end. | ownership::legacy_unconfirmed_may_forget
    pub async fn forget_unconfirmed_retirement(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, OwnershipError> {
        let contained = self.contains_failures();
        let retiring = authority.retiring.load(Ordering::Acquire);
        let cancelled = authority.receiver_cancelled();
        if !unconfirmed_retirement_may_end(contained, retiring, cancelled) {
            return Ok(false);
        }
        let mut complete = authority.cleanup.lock().await;
        if complete.settlement.is_some() || complete.legacy_forgotten {
            return Ok(true);
        }
        let owner = bounded(self.store.owner(&authority.token.agent_id)).await?;
        if !legacy_unconfirmed_may_forget(
            authority.token.identity(),
            owner.as_ref().map(|lease| lease.token.identity()),
        ) {
            return Ok(false);
        }
        self.forget_legacy_authority(authority);
        complete.legacy_forgotten = true;
        Ok(true)
    }

    // formal: core — Clear the authority or remove its slot under the map lock. | BTreeMap | The lock covers the comparison and the change. | agent_ownership::handoff_rules::legacy_slot_change
    fn forget_legacy_authority(&self, authority: &Arc<Authority>) {
        let mut owned = self.owned.lock().unwrap();
        let id = &authority.token.agent_id;
        let slot = owned.get_mut(id);
        let found = slot
            .as_ref()
            .map(|slot| (slot.owns(authority), slot.acquisition.is_some()));
        match (legacy_slot_change(found), slot) {
            (LegacySlotChange::ClearAuthority, Some(slot)) => slot.authority = None,
            (LegacySlotChange::Remove, _) => {
                owned.remove(id);
            }
            _ => {}
        }
    }
}

impl OwnershipCoordinator {
    /// Observe holds once per discovery pass, before the store applies its page limit.
    // formal: core — Compare every held Agent with its current owner and lift the hold of a replaced receiver. | Mutex and tokio clock | Each look takes the pacing lock again. Each read follows a yes; a no is passed forward and the rule decides from every part. | agent_ownership::handoff_rules::hold_is_lifted
    pub async fn background_cleanup_holds(&self) -> BTreeSet<AgentId> {
        let mut ids = self.cleanup_pacing.deferred_ids();
        if holds_are_checked(ids.len(), self.is_ready()) {
            for authority in self.owned().await {
                let id = &authority.token.agent_id;
                let held = ids.contains(id);
                // Reading the validity records an expiry and the comparison clears a
                // replaced receiver's history, so each needs the answer before it.
                let current = held && authority.is_current();
                let owner: &Authority = &authority;
                let replaced = current && self.cleanup_pacing.verified_replacement(owner);
                if hold_is_lifted(held, current, replaced) {
                    ids.remove(id);
                }
            }
        }
        ids
    }

    /// Advisory only. Public control admission and shutdown drain never consult this.
    // formal: core — Read the deferral, compare the receiver of a deferred owner, then read the deferral again. | Mutex and tokio clock | Each look takes the pacing lock again. | agent_ownership::handoff_rules::cleanup_stays_deferred
    pub async fn background_cleanup_deferred(&self, id: &AgentId) -> bool {
        let before = self.cleanup_pacing.deferred(id);
        if before {
            // The comparison clears the history of a replaced receiver.
            if let Some(authority) = self.local(id).await {
                let owner: &Authority = &authority;
                self.cleanup_pacing.verified_replacement(owner);
            }
        }
        let after = self.cleanup_pacing.deferred(id);
        cleanup_stays_deferred(before, after)
    }

    /// `false` retains custody for a later audit; it never means release completed.
    // formal: core — Hand the owner off in the background and return the plain ownership error. | agent_ownership::cleanup_pacing::background_handoff_error
    pub async fn handoff_background(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, OwnershipError> {
        self.handoff_background_classified(authority)
            .await
            .map_err(BackgroundHandoffError::into_ownership_error)
    }

    // formal: core — Retire a contained owner, or hand a paced one off and name an error before the acknowledgement as one of the receiver. | tokio clock and store port | A refused attempt starts nothing. | agent_ownership::cleanup_pacing::background_handoff_error
    pub async fn handoff_background_classified(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, BackgroundHandoffError> {
        if self.contains_failures() {
            return self
                .retirement_background(authority)
                .await
                .map(|result| result.is_some())
                .map_err(BackgroundHandoffError::Ownership);
        }
        let owner: &Authority = authority;
        let Some(mut attempt) = self.cleanup_pacing.begin(owner) else {
            return Ok(false);
        };
        let result = self
            .handoff(authority, async {
                authority
                    .revoke_transports_with_pauses(self.pause_lookup())
                    .await?;
                attempt.confirmed();
                Ok(())
            })
            .await;
        // Legacy handoff can return Unavailable from receiver revocation (or
        // its deadline) before the acknowledgement, or from durable release
        // afterward. The attempt records that boundary even without pacing.
        match result {
            Ok(()) => {
                attempt.confirmed();
                Ok(true)
            }
            Err(error) => Err(background_handoff_error(attempt.acknowledged(), error)),
        }
    }
}
