use super::super::{
    heartbeat_retry::{TransientEpisode, FINAL_HEARTBEAT_WINDOW, HEARTBEAT_RETRY_BUDGET},
    RenewalBatch, DEFAULT_LEASE_MS,
};
use super::heartbeat::RenewalHeartbeat;
use super::renewal::renewal_obsolete;
use super::*;
use cma_operation_runner::ownership::{
    batch_readback_action, lifecycle_confirmation_valid, lifecycle_renewal_due,
    lifecycle_watch_action, BatchReadbackAction, BatchReadbackEvidence, BatchReadbackMode,
    LifecycleRenewalEvidence, LifecycleWatchAction,
};
use futures_util::stream::FuturesUnordered;

#[derive(PartialEq, Eq)]
enum BatchOutcome {
    Settled,
    PartialMatchAborted,
    Unconfirmed,
}

impl OwnershipCoordinator {
    pub(super) async fn renew_all(
        &self,
        owned: &[Arc<Authority>],
        heartbeat: &RenewalHeartbeat,
        episode: Option<TransientEpisode>,
    ) -> Result<(), OwnershipError> {
        let mut owners = Vec::with_capacity(owned.len());
        let member_until = if self.contains_failures() {
            heartbeat.member_deadline - HEARTBEAT_RETRY_BUDGET
        } else {
            heartbeat.member_deadline
        };
        let now = Instant::now();
        let store_until = now + Duration::from_millis(STORE_DEADLINE_MS);
        let mut until = member_until.min(store_until);
        // Check every token on every heartbeat, but leave half the lease for
        // a fenced renewal. A delayed or recovered heartbeat renews immediately.
        let renew_by = now + Duration::from_millis(DEFAULT_LEASE_MS / 2);
        let mut observe_only = self.contains_failures()
            && episode.is_none()
            && heartbeat.member_deadline >= store_until + FINAL_HEARTBEAT_WINDOW
            && self.store.supports_batch_observation()
            && heartbeat.membership.members.iter().any(|member| {
                member.instance_id == self.instance_id
                    && member.max_owned_agents as usize >= owned.len()
            });
        for owner in owned {
            if self.contains_failures() {
                if let Some(error) = owner
                    .settlement_error()
                    .filter(|_| !renewal_obsolete(owner))
                {
                    return Err(error);
                }
                if !owner.is_current()
                    && episode.is_some_and(|episode| owner.retire_retry_expiry(episode))
                {
                    continue;
                }
            }
            if let Some(owner_until) =
                self.live_renewal_deadline(owner, "owner_dispatch_deadline")?
            {
                owners.push(owner);
                until = until.min(owner_until);
                observe_only &= owner_until > renew_by;
            }
        }

        #[cfg(feature = "qualification-hooks")]
        if let Some(hook) = self.qualification_renewal.get() {
            if let Some(index) = owners.iter().position(|owner| hook.selected(owner)) {
                // Fault qualification controls a single synthetic receiver.
                let selected = owners.remove(index);
                let observed = self.renew_owned_with_episode(
                    selected,
                    heartbeat.started,
                    heartbeat.membership.now_ms,
                    episode,
                );
                let ordinary = self.maintain_batch(owners, until, heartbeat, false);
                tokio::try_join!(observed, ordinary)?;
                return Ok(());
            }
        }

        self.maintain_batch(owners, until, heartbeat, observe_only)
            .await
    }

    // formal: blocked — Observe durable custody and sample the live Tokio deadline before applying the readback decision. | unconfirmed_batch_preserves_only_the_original_live_grants_without_replaying
    async fn maintain_batch(
        &self,
        owners: Vec<&Arc<Authority>>,
        until: Instant,
        heartbeat: &RenewalHeartbeat,
        observe_only: bool,
    ) -> Result<(), OwnershipError> {
        if owners.is_empty() {
            return Ok(());
        }
        let readback_mode = if observe_only {
            BatchReadbackMode::ObserveOnly
        } else {
            match self.renew_batch(&owners, until, heartbeat).await? {
                BatchOutcome::Settled => return Ok(()),
                BatchOutcome::PartialMatchAborted => BatchReadbackMode::RetryPartialBatch,
                BatchOutcome::Unconfirmed => BatchReadbackMode::ConfirmUnacknowledgedWrite,
            }
        };
        if Instant::now() >= until {
            return self.cancel_unconfirmed(&owners, "renewal_call_timeout");
        }

        let tokens: Vec<_> = owners.iter().map(|owner| owner.token.clone()).collect();
        let observed =
            match tokio::time::timeout_at(until, self.store.observe_renewal_batch(&tokens)).await {
                Ok(Ok(observed)) if Instant::now() < until => observed,
                Ok(Err(error)) if !matches!(error, OwnershipError::Unavailable(_)) => {
                    return Err(error)
                }
                _ => {
                    return self.cancel_unconfirmed(&owners, "renewal_readback_unavailable");
                }
            };
        let by_agent: BTreeMap<_, _> = observed
            .iter()
            .map(|lease| (&lease.token.agent_id, lease))
            .collect();
        let mut survivors = Vec::new();
        let mut retry_until = until;
        for owner in owners {
            let observed_until = by_agent
                .get(&owner.token.agent_id)
                .filter(|lease| lease.token == owner.token)
                .and_then(|lease| heartbeat.lease_deadline(lease).ok());
            let evidence = match observed_until {
                None => BatchReadbackEvidence::Missing,
                Some(observed) => {
                    match self.live_renewal_deadline(owner, "owner_dispatch_deadline")? {
                        None => BatchReadbackEvidence::OwnerObsolete,
                        Some(deadline) => BatchReadbackEvidence::OwnerLive {
                            deadline,
                            readback_covers_deadline: observed >= deadline,
                        },
                    }
                }
            };
            match batch_readback_action(readback_mode, evidence) {
                BatchReadbackAction::Preserve => {}
                BatchReadbackAction::Contain => {
                    self.contain_unavailable_renewal(owner, "renewal_readback_stale")?;
                }
                BatchReadbackAction::Retry(deadline) => {
                    survivors.push(owner);
                    retry_until = retry_until.min(deadline);
                }
            }
        }
        if !survivors.is_empty() {
            match self.renew_batch(&survivors, retry_until, heartbeat).await? {
                BatchOutcome::Settled => {}
                BatchOutcome::PartialMatchAborted => {
                    self.cancel_unconfirmed(&survivors, "renewal_partial_match_repeated")?
                }
                BatchOutcome::Unconfirmed => {
                    self.cancel_unconfirmed(&survivors, "renewal_store_unavailable")?
                }
            }
        }
        Ok(())
    }

    async fn renew_batch(
        &self,
        owners: &[&Arc<Authority>],
        until: Instant,
        heartbeat: &RenewalHeartbeat,
    ) -> Result<BatchOutcome, OwnershipError> {
        let started = Instant::now();
        if started >= until {
            self.cancel_unconfirmed(owners, "renewal_call_timeout")?;
            return Ok(BatchOutcome::Settled);
        }
        let tokens: Vec<_> = owners.iter().map(|owner| owner.token.clone()).collect();
        let call = tokio::time::timeout_at(until, self.store.renew_batch_until(&tokens, until));
        tokio::pin!(call);
        let mut revocations: FuturesUnordered<_> = owners
            .iter()
            .map(|owner| async move {
                owner.revoked().await;
                *owner
            })
            .collect();
        let result = loop {
            tokio::select! {
                biased;
                Some(owner) = revocations.next() => {
                    if !renewal_obsolete(owner) {
                        return Err(self.maintenance_error("owner_active_deadline", Some(owner), OwnershipError::Stale));
                    }
                }
                result = &mut call => break result,
            }
        };
        let outcome = match &result {
            Ok(Ok(RenewalBatch::Committed(_))) => "committed",
            Ok(Ok(RenewalBatch::PartialMatchAborted)) => "partial_match_aborted",
            Ok(Err(OwnershipError::Unavailable(_))) => "unavailable",
            Ok(Err(_)) => "rejected",
            Err(_) => "timeout",
        };
        tracing::debug!(
            count = owners.len(),
            outcome,
            elapsed_ms = started.elapsed().as_millis() as u64,
            lease_remaining_ms = until.saturating_duration_since(Instant::now()).as_millis() as u64,
            "Agent ownership renewal batch completed"
        );

        if !self.is_ready() && !self.unexpired_planned_stop() {
            return Err(self.maintenance_error(
                "member_batch_deadline",
                None,
                OwnershipError::Stale,
            ));
        }
        match result {
            Ok(Ok(RenewalBatch::Committed(leases))) => {
                self.apply_batch(owners, &leases, heartbeat)?;
                Ok(BatchOutcome::Settled)
            }
            Ok(Ok(RenewalBatch::PartialMatchAborted)) if !self.is_ready() => {
                Err(self.maintenance_error("member_batch_deadline", None, OwnershipError::Stale))
            }
            Ok(Ok(RenewalBatch::PartialMatchAborted)) => Ok(BatchOutcome::PartialMatchAborted),
            Ok(Err(error)) if !matches!(error, OwnershipError::Unavailable(_)) => {
                Err(self.maintenance_error("owner_batch_store", None, error))
            }
            Ok(Err(OwnershipError::Unavailable(_)))
                if self.contains_failures()
                    && self.store.supports_batch_observation()
                    && Instant::now() < until =>
            {
                Ok(BatchOutcome::Unconfirmed)
            }
            failure => {
                let reason = if failure.is_err() {
                    "renewal_call_timeout"
                } else {
                    "renewal_store_unavailable"
                };
                self.cancel_unconfirmed(owners, reason)?;
                Ok(BatchOutcome::Settled)
            }
        }
    }

    fn cancel_unconfirmed(
        &self,
        owners: &[&Arc<Authority>],
        reason: &'static str,
    ) -> Result<(), OwnershipError> {
        for owner in owners {
            self.contain_unavailable_renewal(owner, reason)?;
        }
        Ok(())
    }

    fn apply_batch(
        &self,
        owners: &[&Arc<Authority>],
        leases: &[OwnershipLease],
        heartbeat: &RenewalHeartbeat,
    ) -> Result<(), OwnershipError> {
        let by_agent: BTreeMap<_, _> = leases
            .iter()
            .map(|lease| (&lease.token.agent_id, lease))
            .collect();
        let invalid = || {
            self.maintenance_error(
                "owner_batch_result",
                None,
                OwnershipError::Invalid("batch renewal did not return the exact tokens".into()),
            )
        };
        if by_agent.len() != owners.len() || leases.len() != owners.len() {
            return Err(invalid());
        }
        // Validate the whole response before extending any captured authority.
        for owner in owners {
            let lease = by_agent.get(&owner.token.agent_id).ok_or_else(invalid)?;
            require_same_token(&owner.token, lease).map_err(|_| invalid())?;
            heartbeat.lease_deadline(lease).map_err(|error| {
                self.maintenance_error("owner_store_deadline", Some(owner), error)
            })?;
        }
        for owner in owners {
            self.apply_renewal(
                owner,
                heartbeat.started,
                heartbeat.membership.now_ms,
                by_agent[&owner.token.agent_id],
            )?;
        }
        Ok(())
    }
}

use crate::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};

/// Collection owning a lifecycle operation lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LifecycleResource {
    Sandbox,
    Workspace,
    Agent,
    Outbox,
}

/// The exact row already claimed by the current member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleLeaseClaim {
    pub resource: LifecycleResource,
    pub resource_id: String,
    pub status: String,
    pub lease: ActiveOpLease,
}

impl LifecycleLeaseClaim {
    // formal: blocked — Compare the full legacy claim, including the private admitted fence. | rollback_replaces_executing_watch_during_renewal
    fn matches_rollback(&self, previous: &Self) -> bool {
        let mut expected = previous.clone();
        expected.lease.phase = OpExecPhase::FencingRollback;
        expected.lease.lease_until_ms = self.lease.lease_until_ms;
        *self == expected
    }
}

/// Hold this registration while the owning worker can use the lease. Each
/// update carries a durable confirmation for the originally registered claim.
pub struct TrackedLifecycleLease {
    confirmed: tokio::sync::watch::Sender<Option<LifecycleLeaseClaim>>,
}

impl TrackedLifecycleLease {
    /// A withdrawn entry has no remaining work authority.
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<Option<LifecycleLeaseClaim>> {
        self.confirmed.subscribe()
    }
}

pub(super) struct LifecycleRegistration {
    watch: std::sync::Weak<TrackedLifecycleLease>,
    // A missed renewal withdraws authority while the previous claim still
    // determines which newly proved registrations may replace this watch.
    last_confirmed: LifecycleLeaseClaim,
}

pub(super) type LifecycleClaims =
    std::sync::Mutex<BTreeMap<(LifecycleResource, String), LifecycleRegistration>>;

impl OwnershipCoordinator {
    /// Register a durably confirmed claim. Confirmed R1 may replace its
    /// Executing watch at the same fence, including during an in-flight sweep.
    // formal: blocked — The map and Tokio watch supply and update the current registration under the lock. | rollback_replaces_executing_watch_during_renewal
    pub fn track_lifecycle_lease(
        &self,
        claim: LifecycleLeaseClaim,
    ) -> Result<Arc<TrackedLifecycleLease>, OwnershipError> {
        if claim.lease.owner_member != self.instance_id || !self.is_ready() {
            return Err(OwnershipError::Stale);
        }
        let key = (claim.resource, claim.resource_id.clone());
        let mut active = self.lifecycle_claims.lock().unwrap();
        if let Some(registration) = active.get(&key) {
            if let Some(entry) = registration.watch.upgrade() {
                let current_matches = entry.confirmed.borrow().as_ref() == Some(&claim);
                let previous = &registration.last_confirmed;
                let action = lifecycle_watch_action(
                    previous.lease.op_fence,
                    claim.lease.op_fence,
                    current_matches,
                    previous.lease.phase == OpExecPhase::Executing,
                    previous.lease.lease_until_ms,
                    claim.lease.lease_until_ms,
                );
                match action {
                    LifecycleWatchAction::Reuse => return Ok(entry),
                    LifecycleWatchAction::Refuse => return Err(OwnershipError::Stale),
                    LifecycleWatchAction::RequireExactRollback
                        if !claim.matches_rollback(previous) =>
                    {
                        return Err(OwnershipError::Stale);
                    }
                    LifecycleWatchAction::Replace | LifecycleWatchAction::RequireExactRollback => {}
                }
                entry.confirmed.send_replace(None);
            }
        }
        let entry = Arc::new(TrackedLifecycleLease {
            confirmed: tokio::sync::watch::channel(Some(claim.clone())).0,
        });
        active.insert(
            key,
            LifecycleRegistration {
                watch: Arc::downgrade(&entry),
                last_confirmed: claim,
            },
        );
        Ok(entry)
    }

    /// Renew only operations still registered by their workers. The store
    /// returns the exact leases it confirmed, including the original deadline.
    pub async fn renew_tracked_lifecycle_leases(&self) -> Result<(), OwnershipError> {
        self.renew_tracked_lifecycle_leases_inner(None).await
    }

    /// Renew only registered operations whose remaining lease TTL is at or
    /// below `renew_below_remaining` (or when wall-clock skew exceeds the
    /// lease duration, fail-safe to renewing). Avoids immediate write-lock
    /// contention on freshly admitted 5s operations while preserving first-tick
    /// renewal for operations claimed with <=3s remaining.
    pub async fn renew_due_lifecycle_leases(
        &self,
        renew_below_remaining: Duration,
    ) -> Result<(), OwnershipError> {
        self.renew_tracked_lifecycle_leases_inner(Some(renew_below_remaining))
            .await
    }

    // formal: blocked — The clock, retained watch map and store supply exact claims and apply every validated confirmation under the membership lock. | lifecycle_renewal_validates_all_replies_before_publishing_any
    async fn renew_tracked_lifecycle_leases_inner(
        &self,
        renew_below_remaining: Option<Duration>,
    ) -> Result<(), OwnershipError> {
        if !self.is_ready() {
            return Err(OwnershipError::Stale);
        }
        let wall_now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok());
        let max_fresh_remaining_ms = ActiveOpLease::LEASE_DURATION.as_millis() as i64 + 500;
        let threshold_ms = renew_below_remaining.and_then(|d| i64::try_from(d.as_millis()).ok());
        let captured: Vec<_> = {
            let mut active = self.lifecycle_claims.lock().unwrap();
            active.retain(|_, registration| registration.watch.strong_count() > 0);
            active
                .values()
                .filter_map(|registration| registration.watch.upgrade())
                .filter_map(|entry| {
                    let claim = entry.confirmed.borrow().clone()?;
                    if !lifecycle_renewal_due(
                        wall_now_ms,
                        threshold_ms,
                        claim.lease.lease_until_ms,
                        max_fresh_remaining_ms,
                    ) {
                        return None;
                    }
                    Some((entry, claim))
                })
                .collect()
        };
        if captured.is_empty() {
            return Ok(());
        }
        let claims: Vec<_> = captured.iter().map(|(_, claim)| claim.clone()).collect();
        let cutoff = *self.member_deadline.lock().unwrap();
        let confirmed = tokio::time::timeout_at(
            cutoff,
            self.store
                .renew_lifecycle_leases(&self.instance_id, &claims),
        )
        .await
        .map_err(|_| deadline_exceeded())??;
        let submitted = claims
            .iter()
            .map(|claim| ((claim.resource, claim.resource_id.as_str()), claim))
            .collect::<BTreeMap<_, _>>();
        let mut accepted = BTreeMap::new();
        for renewed in &confirmed {
            let key = (renewed.resource, renewed.resource_id.as_str());
            let claim = submitted.get(&key).ok_or_else(|| {
                OwnershipError::Invalid("lifecycle renewal returned an unsubmitted resource".into())
            })?;
            let mut expected = claim.lease.clone();
            expected.lease_until_ms = renewed.lease.lease_until_ms;
            let max_step = ActiveOpLease::LEASE_DURATION.as_millis() as u64 - 1;
            let previous_reply = accepted.entry(key);
            if !lifecycle_confirmation_valid(
                LifecycleRenewalEvidence {
                    frame_matches: renewed.status == claim.status && expected == renewed.lease,
                    duplicate: matches!(
                        &previous_reply,
                        std::collections::btree_map::Entry::Occupied(_)
                    ),
                    previous_expiry_ms: claim.lease.lease_until_ms,
                    deadline_at_ms: claim.lease.deadline_at_ms,
                    executing: claim.lease.phase == OpExecPhase::Executing,
                    renewed_expiry_ms: renewed.lease.lease_until_ms,
                },
                max_step,
            ) {
                return Err(OwnershipError::Invalid(
                    "lifecycle renewal returned a different claim".into(),
                ));
            }
            previous_reply.or_insert(renewed);
        }

        let current = self.member_deadline.lock().unwrap();
        if *current <= Instant::now() || self.is_draining() || *self.failed.borrow() {
            return Err(OwnershipError::Stale);
        }
        let mut active = self.lifecycle_claims.lock().unwrap();
        for (entry, claim) in captured {
            let key = (claim.resource, claim.resource_id.clone());
            let Some(registration) = active
                .get_mut(&key)
                .filter(|registration| registration.watch.ptr_eq(&Arc::downgrade(&entry)))
            else {
                continue;
            };
            let renewed = accepted.get(&(claim.resource, claim.resource_id.as_str()));
            entry.confirmed.send_if_modified(|current| {
                if current.as_ref() != Some(&claim) {
                    return false;
                }
                *current = renewed.map(|&renewed| {
                    registration.last_confirmed = renewed.clone();
                    renewed.clone()
                });
                true
            });
        }
        Ok(())
    }
}
