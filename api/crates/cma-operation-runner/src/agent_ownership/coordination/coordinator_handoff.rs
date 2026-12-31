use super::*;
use crate::agent_ownership::cleanup_pacing::{
    background_handoff_error, BackgroundHandoffError,
};
use crate::ownership::{legacy_cancelled_successor, legacy_unconfirmed_may_forget};
use std::collections::BTreeSet;

impl OwnershipCoordinator {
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
    pub async fn handoff_during_drain(
        &self,
        authority: &Arc<Authority>,
        revoke_transport: impl std::future::Future<Output = Result<(), OwnershipError>>,
        until: Instant,
    ) -> Result<(), OwnershipError> {
        if self.contains_failures() || !self.is_draining() {
            return Err(OwnershipError::Stale);
        }
        retirement::within(until, self.handoff_legacy(authority, revoke_transport)).await
    }

    async fn handoff_legacy(
        &self,
        authority: &Arc<Authority>,
        revoke_transport: impl std::future::Future<Output = Result<(), OwnershipError>>,
    ) -> Result<(), OwnershipError> {
        // Serialize exact-token retirement through receiver confirmation and
        // durable release. Cancellation leaves completion false for safe retry.
        let mut complete = authority.cleanup.lock().await;
        if complete.settlement.is_some() || complete.legacy_forgotten {
            return Ok(());
        }
        authority.retiring.store(true, Ordering::Release);
        authority.revoke_for("cooperative");
        // Do not shorten the lease until every receiving runtime's cleanup
        // obligation is settled. Delayed input/ACK packets may be in flight.
        revoke_transport.await?;
        // Cooperative cleanup also ends its retry episode. Old completion
        // must not clear observations belonging to a replacement authority.
        if self
            .owned
            .lock()
            .unwrap()
            .get(&authority.token.agent_id)
            .is_some_and(|slot| slot.owns(authority))
        {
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
    // formal: core — Preserve legacy retirement admission and cached settlement. After the Store read, apply the proved exact-owner decision before clearing the local slot. | ownership::legacy_unconfirmed_may_forget
    pub async fn forget_unconfirmed_retirement(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, OwnershipError> {
        if self.contains_failures()
            || !authority.retiring.load(Ordering::Acquire)
            || authority.receiver_cancelled()
        {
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

    fn forget_legacy_authority(&self, authority: &Arc<Authority>) {
        let mut owned = self.owned.lock().unwrap();
        let id = &authority.token.agent_id;
        if let Some(slot) = owned.get_mut(id).filter(|slot| slot.owns(authority)) {
            slot.authority = None;
            if slot.acquisition.is_none() {
                owned.remove(id);
            }
        }
    }
}

impl OwnershipCoordinator {
    /// Observe holds once per discovery pass, before the store applies its page limit.
    pub async fn background_cleanup_holds(&self) -> BTreeSet<AgentId> {
        let mut ids = self.cleanup_pacing.deferred_ids();
        if !ids.is_empty() && self.is_ready() {
            for authority in self.owned().await {
                let id = &authority.token.agent_id;
                if ids.contains(id)
                    && authority.is_current()
                    && self.cleanup_pacing.verified_replacement(authority.as_ref())
                {
                    ids.remove(id);
                }
            }
        }
        ids
    }

    /// Advisory only. Public control admission and shutdown drain never consult this.
    pub async fn background_cleanup_deferred(&self, id: &AgentId) -> bool {
        if !self.cleanup_pacing.deferred(id) {
            return false;
        }
        if let Some(authority) = self.local(id).await {
            self.cleanup_pacing.verified_replacement(authority.as_ref());
        }
        self.cleanup_pacing.deferred(id)
    }

    /// `false` retains custody for a later audit; it never means release completed.
    pub async fn handoff_background(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, OwnershipError> {
        self.handoff_background_classified(authority)
            .await
            .map_err(BackgroundHandoffError::into_ownership_error)
    }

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
        let Some(mut attempt) = self.cleanup_pacing.begin(authority.as_ref()) else {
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
        if result.is_ok() {
            attempt.confirmed();
        }
        // Legacy handoff can return Unavailable from receiver revocation (or
        // its deadline) before the acknowledgement, or from durable release
        // afterward. The attempt records that boundary even without pacing.
        result
            .map(|()| true)
            .map_err(|error| background_handoff_error(attempt.acknowledged(), error))
    }
}
