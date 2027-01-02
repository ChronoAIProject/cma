use super::super::remaining_ns;
use super::*;
pub(super) use crate::agent_ownership::maintenance_rules::error_reason;
use crate::agent_ownership::maintenance_rules::{
    containment, owner_renewal_end, refused_extension_is_settled, renewal_is_obsolete,
    retired_owner_is_skipped, retry_expiry_is_asked, revoked_renewal_goes_on, Containment,
    OwnerRenewalEnd,
};
use crate::agent_ownership::readiness_rules::{
    deadline_is_ahead, grant_may_read_view, grant_view, renewal_member, GrantView,
};
use crate::ownership::{
    grant_placement_refresh, lease_span_exceeds_minimum, owner_renewal_gate, GrantPlacementRefresh,
    OwnerRenewalGate,
};

#[cfg(test)]
type BeforeRenewalDeadline = Box<dyn Fn(&Authority, &'static str) + Send>;

#[cfg(test)]
tokio::task_local! {
    pub(super) static BEFORE_RENEWAL_DEADLINE: BeforeRenewalDeadline;
}

impl OwnershipCoordinator {
    // formal: core — Renew one owner without an open retry. | tokio clock and watch | The store window bounds the call. | agent_ownership::maintenance_rules::owner_renewal_end
    pub(super) async fn renew_owned(
        &self,
        authority: &Arc<Authority>,
        started: Instant,
        now_ms: i64,
    ) -> Result<(), OwnershipError> {
        self.renew_owned_with_episode(authority, started, now_ms, None)
            .await
    }

    // formal: core — Renew one owner, then publish its lease, contain it or refuse the answer. | tokio clock and watch | The authority revokes itself at its own deadline while the call runs. An expiry is read and retired only where the answer before it asks for that; otherwise a no is passed forward and the last rule decides from every part. Also decided by agent_ownership::maintenance_rules::retry_expiry_is_asked, agent_ownership::maintenance_rules::retired_owner_is_skipped, agent_ownership::maintenance_rules::revoked_renewal_goes_on. | agent_ownership::maintenance_rules::owner_renewal_end
    pub(super) async fn renew_owned_with_episode(
        &self,
        authority: &Arc<Authority>,
        started: Instant,
        now_ms: i64,
        episode: Option<super::super::heartbeat_retry::TransientEpisode>,
    ) -> Result<(), OwnershipError> {
        if self.contains_failures() {
            // Read the receiver outcome before rechecking retirement: a
            // concurrent retirement can register a failure between the two.
            if let Some(error) = authority
                .settlement_error()
                .filter(|_| !renewal_obsolete(authority))
            {
                return Err(error);
            }
        }
        let normalize = || {
            retry_expiry_is_asked(self.contains_failures(), self.is_ready())
                && episode.is_some_and(|episode| authority.retire_retry_expiry(episode))
        };
        // Reading the validity records an expiry, so read it only under the
        // policy that uses it. Retire the expiry only of an owner that ended.
        let passed_over = || {
            let contained = self.contains_failures();
            let current = !contained || authority.is_current();
            let retired = !current && normalize();
            retired_owner_is_skipped(contained, current, retired)
        };
        let fatal = |stage, error| self.maintenance_error(stage, Some(authority), error);
        if passed_over() {
            return Ok(());
        }
        let Some(previous_deadline) =
            self.live_renewal_deadline(authority, "owner_dispatch_deadline")?
        else {
            return Ok(());
        };
        let renewal = tokio::time::timeout(Duration::from_millis(STORE_DEADLINE_MS), async {
            #[cfg(feature = "qualification-hooks")]
            if let Some(hook) = self.qualification_renewal.get() {
                let window = super::qualification::RenewalWindow { started, now_ms };
                if self.contains_failures() {
                    return authority
                        .renew_store_qualified(window, || hook.take_renewal(authority, window))
                        .await;
                }
                if let Some(attempt) = hook.take_renewal(authority, window) {
                    let result = attempt.write.await;
                    return attempt
                        .waiter
                        .deliver(result, window, &authority.token)
                        .await;
                }
            }
            if self.contains_failures() {
                authority.renew_store_owned().await
            } else {
                self.store.renew(&authority.token).await
            }
        });
        tokio::pin!(renewal);
        let result = tokio::select! {
            biased;
            _ = authority.revoked() => {
                let obsolete = renewal_obsolete(authority);
                let retired = !obsolete && normalize();
                if !revoked_renewal_goes_on(obsolete, retired) {
                    return Err(fatal("owner_active_deadline", OwnershipError::Stale));
                }
                // A deliberate handoff/cancellation must not revive authority.
                // Still classify a returned protocol/record failure as fatal.
                renewal.await
            }
            result = &mut renewal => result,
        };
        // Use the dispatch deadline so the sample shows how close the call came to losing the lease.
        let headroom = previous_deadline.saturating_duration_since(Instant::now());
        metrics::histogram!("cma_agent_ownership_renewal_headroom_seconds")
            .record(headroom.as_secs_f64());
        match owner_renewal_end(result.ok(), renewal_obsolete(authority)) {
            OwnerRenewalEnd::Contain(reason) => self.contain_unavailable_renewal(authority, reason),
            OwnerRenewalEnd::Skip => Ok(()),
            OwnerRenewalEnd::Refuse(error) => Err(fatal("owner_store_renew", error)),
            OwnerRenewalEnd::Publish(lease) => {
                // A different token is an invariant failure, not a late success
                // for this captured authority, even if it has since retired.
                require_same_token(&authority.token, &lease)
                    .map_err(|error| fatal("owner_same_token", error))?;
                let until = deadline(started, now_ms, lease.expires_at_ms)
                    .map_err(|error| fatal("owner_store_deadline", error))?;
                if passed_over() {
                    return Ok(());
                }
                let Some(_member) = self.member_for_owner_publication(authority)? else {
                    return Ok(());
                };
                match authority.renew_until(until) {
                    Ok(()) => Ok(()),
                    Err(_) if renewal_obsolete(authority) => Ok(()),
                    Err(error) => Err(fatal("owner_local_renew", error)),
                }
            }
        }
    }

    // formal: core — Check the returned token, then extend the local authority under the member lock. | tokio clock and watch | The lock keeps a drain and the last validity check in order. | agent_ownership::maintenance_rules::refused_extension_is_settled
    pub(super) fn apply_renewal(
        &self,
        authority: &Authority,
        started: Instant,
        now_ms: i64,
        lease: &OwnershipLease,
    ) -> Result<(), OwnershipError> {
        let fatal = |stage, error| self.maintenance_error(stage, Some(authority), error);
        require_same_token(&authority.token, lease)
            .map_err(|error| fatal("owner_same_token", error))?;
        let until = deadline(started, now_ms, lease.expires_at_ms)
            .map_err(|error| fatal("owner_store_deadline", error))?;
        let Some(member) = self.member_for_owner_publication(authority)? else {
            return Ok(());
        };
        match authority.renew_until(until) {
            Ok(()) => Ok(()),
            Err(_)
                if refused_extension_is_settled(
                    remaining_ns(*member, Instant::now()),
                    renewal_obsolete(authority),
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(fatal("owner_local_renew", error)),
        }
    }

    // Keep stop_admission serialized with the final validity check and lease extension.
    // formal: core — Hold the member lock while the owner may still be extended. | tokio clock and watch | The caller keeps the returned guard until the extension is done. | ownership::owner_renewal_gate
    fn member_for_owner_publication(
        &self,
        authority: &Authority,
    ) -> Result<Option<std::sync::MutexGuard<'_, Instant>>, OwnershipError> {
        let member = self.member_deadline.lock().unwrap();
        let deadline =
            self.owner_deadline_under_member_lock(authority, "owner_result_deadline", *member)?;
        Ok(deadline.map(|_| member))
    }

    // formal: core — Read the deadline of an owner that may be renewed now. | tokio clock and watch | One lock covers the two clock samples. | ownership::owner_renewal_gate
    pub(super) fn live_renewal_deadline(
        &self,
        authority: &Authority,
        stage: &'static str,
    ) -> Result<Option<Instant>, OwnershipError> {
        let member = self.member_deadline.lock().unwrap();
        self.owner_deadline_under_member_lock(authority, stage, *member)
    }

    // formal: core — Sample the owner deadline, then the failure, the member lease, the drain and the policy under the member lock. | tokio clock and watch | An owner that is already obsolete is skipped before any sample. | agent_ownership::readiness_rules::renewal_member
    fn owner_deadline_under_member_lock(
        &self,
        authority: &Authority,
        stage: &'static str,
        member: Instant,
    ) -> Result<Option<Instant>, OwnershipError> {
        if renewal_obsolete(authority) {
            return Ok(None);
        }
        #[cfg(test)]
        let _ = BEFORE_RENEWAL_DEADLINE.try_with(|hook| hook(authority, stage));
        let established = authority.established_deadline();
        let now = Instant::now();
        let ahead = deadline_is_ahead(established.map(|until| remaining_ns(until, now)));
        let deadline = established.filter(|_| ahead);
        let failed = *self.failed.borrow();
        let member_ns = remaining_ns(member, Instant::now());
        let draining = self.is_draining();
        let contained = self.contains_failures();
        let obsolete = renewal_obsolete(authority);
        let membership = renewal_member(failed, member_ns, draining, contained, obsolete);
        match owner_renewal_gate(membership, deadline) {
            OwnerRenewalGate::Proceed(until) => Ok(Some(until)),
            OwnerRenewalGate::Skip => Ok(None),
            OwnerRenewalGate::Refuse => {
                Err(self.maintenance_error(stage, Some(authority), OwnershipError::Stale))
            }
        }
    }

    // formal: core — Cancel the receiver of one owner and refuse if the owner was lost. | tokio clock and watch | Validity and cancellation share the deadline lock of the authority. | agent_ownership::maintenance_rules::containment
    pub(super) fn contain_unavailable_renewal(
        &self,
        authority: &Authority,
        reason: &'static str,
    ) -> Result<(), OwnershipError> {
        let fatal = |stage, error| self.maintenance_error(stage, Some(authority), error);
        if renewal_obsolete(authority) {
            return Ok(());
        }
        if !self.is_ready() {
            return Err(fatal("member_before_containment", OwnershipError::Stale));
        }
        // Validity and cancellation share the authority's deadline lock. A
        // racing expiry or generic revocation can never become containment.
        let end = authority.cancel_receiver_from(reason);
        if !self.is_ready() {
            return Err(fatal("member_after_containment", OwnershipError::Stale));
        }
        // A handoff can win between the obsolete check and cancellation.
        // Its result is obsolete; do not relabel the revoked authority.
        match containment(end, authority.retiring.load(Ordering::Acquire)) {
            Containment::Cancelled => {
                use sha2::{Digest, Sha256};
                let agent_sha256 = format!(
                    "{:x}",
                    Sha256::digest(authority.token.agent_id.as_str().as_bytes())
                );
                let instance_sha256 = format!("{:x}", Sha256::digest(self.instance_id.as_bytes()));
                tracing::warn!(target: "layer2_core::agent_ownership::coordinator::renewal", scope = "agent", stage = "owner_store_renew", reason,
                    outcome = "cancelled_while_live", %agent_sha256, %instance_sha256,
                    epoch = authority.token.epoch, "Unavailable renewal cancelled one Agent authority");
                Ok(())
            }
            Containment::Settled => Ok(()),
            Containment::OwnerLost => {
                Err(fatal("owner_containment_deadline", OwnershipError::Stale))
            }
        }
    }

    /// Ensure the placement view has fresh validity before a receiver challenge.
    /// Renews the local member lease when the local deadline limits placement;
    /// otherwise refreshes peer membership from the store.
    // formal: core — Reuse, renew or read the view under the maintenance guards and return it only while it runs. | tokio clock and watch | The guards keep one writer of the member lease. | agent_ownership::readiness_rules::grant_view
    pub async fn refresh_placement_for_grant(
        &self,
        min_remaining: Duration,
    ) -> Result<ConfirmedMembership, OwnershipError> {
        let minimum_ns = min_remaining.as_nanos();
        let local_limited = {
            let current = *self.member_deadline.lock().unwrap();
            let remaining = current.saturating_duration_since(Instant::now());
            !lease_span_exceeds_minimum(remaining.as_nanos(), minimum_ns)
        };
        if local_limited {
            let _maintenance = self.maintenance.lock().await;
            // A preceding grant can already have renewed the local member.
            // Reuse its confirmation only if every peer has enough validity.
            let serving = self.is_ready();
            {
                let updates = self.membership_updates.borrow();
                let view = match &*updates {
                    MembershipUpdate::Confirmed(view) => Some(view),
                    MembershipUpdate::Unavailable { .. } => None,
                };
                let now = Instant::now();
                let view_ns =
                    view.map(|view| view.valid_until.saturating_duration_since(now).as_nanos());
                match (grant_view(serving, view_ns, minimum_ns), view) {
                    (GrantView::Refuse, _) => return Err(OwnershipError::Stale),
                    (GrantView::Reuse, Some(view)) => return Ok(view.clone()),
                    _ => {}
                }
            }
            // Contained heartbeats own the deadline through reply validation
            // and across retries. Refresh placement without racing that writer.
            let retry = self.retry.try_lock().ok();
            let contained = self.contains_failures();
            let active_episode = if contained {
                retry.as_ref().map(|state| state.has_episode())
            } else {
                None
            };
            let remaining = {
                let current = *self.member_deadline.lock().unwrap();
                current.saturating_duration_since(Instant::now())
            };
            let refresh = grant_placement_refresh(
                remaining.as_nanos(),
                minimum_ns,
                contained,
                active_episode,
            );
            let member_renewed = if refresh == GrantPlacementRefresh::RenewMember {
                let on_drain =
                    |stage| Err(self.maintenance_error(stage, None, OwnershipError::Stale));
                let renewed = self.refresh_membership(on_drain).await?;
                Some(renewed.is_some())
            } else {
                drop(retry);
                self.refresh_membership_view().await?;
                None
            };
            if !grant_may_read_view(member_renewed) {
                return Err(OwnershipError::Unavailable(
                    "member lease renewal skipped during placement refresh".into(),
                ));
            }
        } else {
            self.refresh_membership_view().await?;
        }
        let updates = self.membership_updates.borrow();
        let view = match &*updates {
            MembershipUpdate::Confirmed(view) => Some(view),
            MembershipUpdate::Unavailable { .. } => None,
        };
        let now = Instant::now();
        let ahead = deadline_is_ahead(view.map(|view| remaining_ns(view.valid_until, now)));
        view.filter(|_| ahead).cloned().ok_or(OwnershipError::Stale)
    }
}

// formal: core — Read the retirement flag, then the cancellation of the receiver. | tokio clock and watch | The retirement flag is read before the receiver. | agent_ownership::maintenance_rules::renewal_is_obsolete
pub(super) fn renewal_obsolete(authority: &Authority) -> bool {
    renewal_is_obsolete(
        authority.retiring.load(Ordering::Acquire),
        authority.receiver_cancelled(),
    )
}
