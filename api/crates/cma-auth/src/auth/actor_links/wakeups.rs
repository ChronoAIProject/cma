//! Durable source for callback continuations. Execution remains provider-owned.
use super::*;
use crate::actor_wakeup_rules::{self as rules, WakeupChange, WakeupCustody};

impl AuthState {
    /// A provider continuation capability selects already-attested CMA context;
    /// it is never a newly signed user event or fresh creation confirmation.
    // formal: core — Read and recheck retained grant authority through AuthStore and the token provider before accepting the exact live notification. | actor_wakeup_rules::wakeup_reference | actor_wakeup_rules::wakeup_continuation_scope | actor_wakeup_rules::wakeup_continuation_matches | actor_wakeup_rules::wakeup_reply_is_live
    pub async fn authorized_actor_continuation(
        &self,
        reference: &str,
    ) -> Result<(EventActor, ActorLinkOrigin), BotError> {
        let mut parts = reference.split('.');
        let (grant_id, notification_id) = rules::wakeup_reference(
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        )
        .ok_or(BotError::Forbidden)?;
        let row = self.link_record(grant_id).await?;
        self.link_token(&row).await?;
        let current = self.link_record(grant_id).await?;
        if !current.same_active_authority(&row)
            || !rules::wakeup_continuation_scope(current.grant()?.scope)
        {
            return Err(BotError::Forbidden);
        }
        let wakeup = current.wakeup.ok_or(BotError::Forbidden)?;
        let origin = current.origin.ok_or(BotError::Forbidden)?;
        if !rules::wakeup_continuation_matches(&wakeup, notification_id)
            || !rules::wakeup_reply_is_live(origin.reply_expires_at, now())
        {
            return Err(BotError::Forbidden);
        }
        Ok((current.actor, origin))
    }

    // formal: core — Read the stored grant and verify its token only after the proved sender match. | actor_wakeup_rules::wakeup_actor_matches
    pub async fn current_actor_grant(
        &self,
        grant_id: &str,
        actor: &EventActor,
    ) -> Result<ActorGrant, BotError> {
        let row = self.link_record(grant_id).await?;
        if !rules::wakeup_actor_matches(&row.actor.wakeup_identity(), &actor.wakeup_identity()) {
            return Err(BotError::Forbidden);
        }
        self.link_token(&row).await?;
        row.grant()
    }

    // formal: core — Read due rows through the asynchronous AuthStore at the proved limit and return their stored IDs. | actor_wakeup_rules::wakeup_read_limit
    pub async fn pending_actor_wakeups(
        &self,
        limit: usize,
    ) -> Result<Vec<ActorWakeupCandidate>, BotError> {
        let Some(limit) = rules::wakeup_read_limit(limit) else {
            return Ok(vec![]);
        };
        let rows = self
            .store
            .due_actor_wakeups(now(), limit)
            .await
            .map_err(|_| BotError::Unavailable)?;
        rows.into_iter()
            .map(|row| {
                row.validate().map_err(|_| BotError::Unavailable)?;
                let wakeup = row.wakeup.ok_or(BotError::Unavailable)?;
                Ok(ActorWakeupCandidate {
                    grant_id: row.link_id,
                    notification_id: wakeup.notification_id,
                })
            })
            .collect()
    }

    // formal: core — Use AuthStore and token IO at the existing claim, expiry and revocation boundaries. | actor_wakeup_rules::wakeup_holder_allowed | actor_wakeup_rules::wakeup_claim_due_at | actor_wakeup_rules::wakeup_is_due | actor_wakeup_rules::wakeup_reply_is_live | actor_wakeup_rules::wakeup_claimed | actor_wakeup_rules::wakeup_attempts | actor_wakeup_rules::advance_wakeup_revision
    pub async fn claim_actor_wakeup(
        &self,
        grant_id: &str,
        notification_id: &str,
        holder: &str,
        lease_seconds: u64,
    ) -> Result<Option<ActorWakeupNotification>, BotError> {
        if !rules::wakeup_holder_allowed(holder) {
            return Err(BotError::Forbidden);
        }
        // Every acquisition gets a fresh fencing token, even if a restarted
        // replica reuses its diagnostic holder name.
        let lease_holder = format!("{holder}:{}", uuid::Uuid::new_v4().simple());
        for _ in 0..rules::wakeup_attempts() {
            let mut row = self.link_record(grant_id).await?;
            let Some(wakeup) = &row.wakeup else {
                return Ok(None);
            };
            let Some(due) =
                rules::wakeup_claim_due_at(wakeup, notification_id, row.active, row.revoked)
            else {
                return Ok(None);
            };
            if !rules::wakeup_is_due(due, now()) {
                return Ok(None);
            }
            let origin = row.origin.clone().ok_or(BotError::Unavailable)?;
            if !rules::wakeup_reply_is_live(origin.reply_expires_at, now()) {
                self.cancel_expired_wakeup(row).await?;
                return Ok(None);
            }
            if let Err(error) = self.link_token(&row).await {
                if matches!(error, BotError::Forbidden) {
                    self.revoke_actor_link(&row.actor, &row.link_id).await?;
                    return Ok(None);
                }
                return Err(error);
            }
            let notification = ActorWakeupNotification {
                notification_id: notification_id.into(),
                grant: row.grant()?,
                actor: row.actor.clone(),
                origin,
                lease_holder: lease_holder.clone(),
            };
            let revision = row.revision;
            row.wakeup.as_mut().ok_or(BotError::Unavailable)?.state =
                rules::wakeup_claimed(&lease_holder, now(), lease_seconds);
            row.revision = rules::advance_wakeup_revision(revision);
            if self
                .store
                .replace_actor_link(Some(revision), row)
                .await
                .map_err(|_| BotError::Unavailable)?
            {
                return Ok(Some(notification));
            }
        }
        Err(BotError::Conflict)
    }

    // formal: core — Write the cancellation through AuthStore with the original revision and proved next revision. | actor_wakeup_rules::advance_wakeup_revision
    async fn cancel_expired_wakeup(&self, mut row: ActorLinkRecord) -> Result<(), BotError> {
        let revision = row.revision;
        row.wakeup.as_mut().ok_or(BotError::Unavailable)?.state = ActorWakeupState::Cancelled;
        row.revision = rules::advance_wakeup_revision(revision);
        self.store
            .replace_actor_link(Some(revision), row)
            .await
            .map_err(|_| BotError::Unavailable)?;
        Ok(())
    }

    // formal: core — Observe the clock and request a renewal with the bounded lease. | actor_wakeup_rules::wakeup_claimed | actor_wakeup_rules::wakeup_change
    pub async fn renew_actor_wakeup(
        &self,
        notification: &ActorWakeupNotification,
        lease_seconds: u64,
    ) -> Result<(), BotError> {
        self.change_actor_wakeup(
            notification,
            rules::wakeup_claimed(&notification.lease_holder, now(), lease_seconds),
        )
        .await
    }

    // formal: core — Observe the clock and request a release with the bounded retry delay. | actor_wakeup_rules::wakeup_released | actor_wakeup_rules::wakeup_change
    pub async fn release_actor_wakeup(
        &self,
        notification: &ActorWakeupNotification,
        retry_after_seconds: u64,
    ) -> Result<(), BotError> {
        self.change_actor_wakeup(
            notification,
            rules::wakeup_released(now(), retry_after_seconds),
        )
        .await
    }

    // formal: core — Require a valid receipt before requesting an acknowledged state. | actor_wakeup_rules::wakeup_acknowledgment | actor_wakeup_rules::wakeup_change
    pub async fn ack_actor_wakeup(
        &self,
        notification: &ActorWakeupNotification,
        receipt: &str,
    ) -> Result<(), BotError> {
        let next = rules::wakeup_acknowledgment(receipt).ok_or(BotError::Forbidden)?;
        self.change_actor_wakeup(notification, next).await
    }

    // formal: core — Request the fixed cancelled state through the same custody and lease checks. | actor_wakeup_rules::wakeup_change
    pub async fn cancel_actor_wakeup(
        &self,
        notification: &ActorWakeupNotification,
    ) -> Result<(), BotError> {
        self.change_actor_wakeup(notification, ActorWakeupState::Cancelled)
            .await
    }

    // formal: core — Compare the opaque serde_json payload and use AuthStore and provider IO after checking the proved custody and lease rules. | actor_wakeup_rules::wakeup_custody_matches | actor_wakeup_rules::wakeup_change | actor_wakeup_rules::wakeup_attempts | actor_wakeup_rules::advance_wakeup_revision
    async fn change_actor_wakeup(
        &self,
        notification: &ActorWakeupNotification,
        next: ActorWakeupState,
    ) -> Result<(), BotError> {
        for _ in 0..rules::wakeup_attempts() {
            let mut row = self.link_record(&notification.grant.grant_id).await?;
            let grant = row.grant()?;
            let origin = row.origin.as_ref().ok_or(BotError::Forbidden)?;
            let current = WakeupCustody {
                actor: row.actor.wakeup_identity(),
                subject: grant.subject.as_str(),
                incarnation: &grant.credential_incarnation,
                origin: origin.wakeup_identity(),
            };
            let issued = WakeupCustody {
                actor: notification.actor.wakeup_identity(),
                subject: notification.grant.subject.as_str(),
                incarnation: &notification.grant.credential_incarnation,
                origin: notification.origin.wakeup_identity(),
            };
            if !rules::wakeup_custody_matches(&current, &issued)
                || origin.source_event.payload != notification.origin.source_event.payload
            {
                return Err(BotError::Forbidden);
            }
            self.link_token(&row).await?;
            let wakeup = row.wakeup.as_mut().ok_or(BotError::Forbidden)?;
            match rules::wakeup_change(
                wakeup,
                &notification.notification_id,
                &notification.lease_holder,
                &next,
            ) {
                WakeupChange::WrongNotification => return Err(BotError::Forbidden),
                WakeupChange::AlreadyApplied => return Ok(()),
                WakeupChange::Conflict => return Err(BotError::Conflict),
                WakeupChange::CheckLease { expires_at } => {
                    if !rules::wakeup_reply_is_live(expires_at, now()) {
                        return Err(BotError::Conflict);
                    }
                }
            }
            let revision = row.revision;
            wakeup.state = next.clone();
            row.revision = rules::advance_wakeup_revision(revision);
            if self
                .store
                .replace_actor_link(Some(revision), row)
                .await
                .map_err(|_| BotError::Unavailable)?
            {
                return Ok(());
            }
        }
        Err(BotError::Conflict)
    }
}
