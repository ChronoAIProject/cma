use super::super::{
    heartbeat_retry::{TransientEpisode, FINAL_HEARTBEAT_WINDOW, HEARTBEAT_RETRY_BUDGET},
    RenewalBatch, DEFAULT_LEASE_MS,
};
use super::heartbeat::RenewalHeartbeat;
use super::renewal::renewal_obsolete;
use super::*;
use crate::agent_ownership::batch_observation::{
    batch_observation_plan, member_has_batch_capacity, BatchReadObservation, BatchReadPlan,
};
use crate::agent_ownership::batch_write::{
    batch_receipt_count_matches, batch_write_plan, BatchWritePlan,
};
use crate::agent_ownership::maintenance_rules::{
    member_is_serving, observation_is_enough, retired_owner_is_skipped,
    unconfirmed_write_is_read_back,
};
use crate::agent_ownership::readiness_rules::{
    claim_may_be_tracked, lifecycle_publication, lifecycle_reply, LifecyclePublication,
    LifecycleReply,
};
use crate::ownership::{
    batch_readback_action, lease_span_is_live, lifecycle_confirmation_valid, lifecycle_renewal_due,
    lifecycle_watch_action, same_lifecycle_claim, same_owner, BatchReadbackAction,
    BatchReadbackEvidence, BatchReadbackMode, LifecycleClaimFrame, LifecycleWatchAction,
};
use futures_util::stream::FuturesUnordered;

#[derive(PartialEq, Eq)]
enum BatchOutcome {
    Settled,
    PartialMatchAborted,
    Unconfirmed,
}

impl OwnershipCoordinator {
    // formal: core — Choose between reading and renewing the owners, then settle them as one batch. | tokio clock and watch | Every cutoff is the earliest of the member, the store window and the owners. An expiry is retired only for an owner that ended; otherwise a no is passed forward and the rule decides from every part. Also decided by agent_ownership::maintenance_rules::retired_owner_is_skipped. | agent_ownership::maintenance_rules::observation_is_enough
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
        let mut observe_only = observation_is_enough(
            self.contains_failures(),
            episode.is_some(),
            remaining_ns(
                store_until + FINAL_HEARTBEAT_WINDOW,
                heartbeat.member_deadline,
            ),
            self.store.supports_batch_observation(),
            member_has_batch_capacity(&heartbeat.membership, &self.instance_id, owned.len()),
        );
        for owner in owned {
            if self.contains_failures() {
                if let Some(error) = owner
                    .settlement_error()
                    .filter(|_| !renewal_obsolete(owner))
                {
                    return Err(error);
                }
                let current = owner.is_current();
                let retired = !current
                    && episode.is_some_and(|episode| owner.retire_retry_expiry(episode));
                if retired_owner_is_skipped(self.contains_failures(), current, retired) {
                    continue;
                }
            }
            if let Some(owner_until) =
                self.live_renewal_deadline(owner, "owner_dispatch_deadline")?
            {
                owners.push(owner);
                until = until.min(owner_until);
                observe_only &= lease_span_is_live(remaining_ns(owner_until, renew_by));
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

    // formal: core — Read the Store under the original cutoff, apply the checked read plan, and feed exact token and deadline evidence into batch_readback_action. | agent_ownership::batch_observation::batch_observation_plan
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
        if !lease_span_is_live(remaining_ns(until, Instant::now())) {
            return self.cancel_unconfirmed(&owners, "renewal_call_timeout");
        }

        let tokens: Vec<_> = owners.iter().map(|owner| owner.token.clone()).collect();
        let observation =
            match tokio::time::timeout_at(until, self.store.observe_renewal_batch(&tokens)).await {
                Ok(Ok(leases)) => BatchReadObservation::Read {
                    leases,
                    remaining_ns: remaining_ns(until, Instant::now()),
                },
                Ok(Err(error)) => BatchReadObservation::StoreError(error),
                Err(_) => BatchReadObservation::TimedOut,
            };
        let observed = match batch_observation_plan(observation) {
            BatchReadPlan::Reconcile(leases) => leases,
            BatchReadPlan::Refuse(error) => return Err(error),
            BatchReadPlan::Contain => {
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
                .filter(|lease| same_owner(owner.token.identity(), lease.token.identity()))
                .and_then(|lease| heartbeat.lease_deadline(lease).ok());
            let evidence = match observed_until {
                None => BatchReadbackEvidence::Missing,
                Some(observed) => {
                    match self.live_renewal_deadline(owner, "owner_dispatch_deadline")? {
                        None => BatchReadbackEvidence::OwnerObsolete,
                        Some(deadline) => BatchReadbackEvidence::OwnerLive {
                            deadline,
                            remaining_ns: super::super::remaining_ns(deadline, heartbeat.started),
                            observed_remaining_ns: super::super::remaining_ns(
                                observed,
                                heartbeat.started,
                            ),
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

    // formal: core — Write one batch while no owner is lost, then apply, read back, contain or refuse it. | tokio clock and watch | The revocation of an owner ends the wait for the reply. The write plan asks for the later checks; each answer is passed forward by itself. Also decided by agent_ownership::coordinator_rules::maintenance_point. | agent_ownership::batch_write::batch_write_plan
    async fn renew_batch(
        &self,
        owners: &[&Arc<Authority>],
        until: Instant,
        heartbeat: &RenewalHeartbeat,
    ) -> Result<BatchOutcome, OwnershipError> {
        let started = Instant::now();
        if !lease_span_is_live(remaining_ns(until, started)) {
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
        tracing::debug!(target: "layer2_core::agent_ownership::coordinator::batch",
            count = owners.len(),
            outcome,
            elapsed_ms = started.elapsed().as_millis() as u64,
            lease_remaining_ms = until.saturating_duration_since(Instant::now()).as_millis() as u64,
            "Agent ownership renewal batch completed"
        );

        if self.maintenance_checkpoint() == MaintenancePoint::Fail {
            return Err(self.maintenance_error(
                "member_batch_deadline",
                None,
                OwnershipError::Stale,
            ));
        }
        match batch_write_plan(result.ok()) {
            BatchWritePlan::Apply(leases) => {
                self.apply_batch(owners, &leases, heartbeat)?;
                Ok(BatchOutcome::Settled)
            }
            // Each owner is renewed alone next, which a planned stop does not excuse.
            BatchWritePlan::CheckPartialFallback => {
                match maintenance_point(self.is_ready(), false) {
                    MaintenancePoint::Continue => Ok(BatchOutcome::PartialMatchAborted),
                    MaintenancePoint::Stop | MaintenancePoint::Fail => Err(self
                        .maintenance_error("member_batch_deadline", None, OwnershipError::Stale)),
                }
            }
            BatchWritePlan::Reject(error) => {
                Err(self.maintenance_error("owner_batch_store", None, error))
            }
            BatchWritePlan::CheckUnconfirmedObservation
                if unconfirmed_write_is_read_back(
                    self.contains_failures(),
                    self.store.supports_batch_observation(),
                    remaining_ns(until, Instant::now()),
                ) =>
            {
                Ok(BatchOutcome::Unconfirmed)
            }
            BatchWritePlan::CheckUnconfirmedObservation => {
                self.cancel_unconfirmed(owners, "renewal_store_unavailable")?;
                Ok(BatchOutcome::Settled)
            }
            BatchWritePlan::ContainTimedOut => {
                self.cancel_unconfirmed(owners, "renewal_call_timeout")?;
                Ok(BatchOutcome::Settled)
            }
        }
    }

    // formal: core — Contain each owner in turn and stop at the first one that was lost. | tokio clock and watch | Each authority is cancelled under its own lock. | agent_ownership::maintenance_rules::containment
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

    // formal: core — Check the receipt counts and each exact token and deadline before applying any receipt in the original owner order. | agent_ownership::batch_write::batch_receipt_count_matches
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
        if !batch_receipt_count_matches(owners.len(), leases.len(), by_agent.len()) {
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

use cma_sandbox_domain::lease::ActiveOpLease;

pub use crate::ownership::LifecycleResource;

/// The exact row already claimed by the current member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleLeaseClaim {
    pub resource: LifecycleResource,
    pub resource_id: String,
    pub status: String,
    pub lease: ActiveOpLease,
}

impl LifecycleLeaseClaim {
    // formal: blocked — Borrow the exact legacy frame held by the watch. | rollback_replaces_executing_watch_during_renewal
    fn frame(&self) -> LifecycleClaimFrame<'_> {
        LifecycleClaimFrame {
            resource: self.resource,
            resource_id: &self.resource_id,
            status: &self.status,
            lease: &self.lease,
        }
    }
}

/// Hold this registration while the owning worker can use the lease. Each
/// update carries a durable confirmation for the originally registered claim.
pub struct TrackedLifecycleLease {
    confirmed: tokio::sync::watch::Sender<Option<LifecycleLeaseClaim>>,
}

impl TrackedLifecycleLease {
    /// A withdrawn entry has no remaining work authority.
    // formal: no decision — Return a new receiver of the confirmed claim.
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
    // formal: core — Register the claim of this serving member and replace an older watch under the map lock. | tokio watch | The map lock keeps the comparison and the replacement together. | agent_ownership::readiness_rules::claim_may_be_tracked
    pub fn track_lifecycle_lease(
        &self,
        claim: LifecycleLeaseClaim,
    ) -> Result<Arc<TrackedLifecycleLease>, OwnershipError> {
        let serving = self.is_ready();
        if !claim_may_be_tracked(&claim.lease.owner_member, &self.instance_id, serving) {
            return Err(OwnershipError::Stale);
        }
        let key = (claim.resource, claim.resource_id.clone());
        let mut active = self.lifecycle_claims.lock().unwrap();
        if let Some(registration) = active.get(&key) {
            if let Some(entry) = registration.watch.upgrade() {
                let action = {
                    let current = entry.confirmed.borrow();
                    lifecycle_watch_action(
                        registration.last_confirmed.frame(),
                        current.as_ref().map(LifecycleLeaseClaim::frame),
                        claim.frame(),
                    )
                };
                match action {
                    LifecycleWatchAction::Reuse => return Ok(entry),
                    LifecycleWatchAction::Refuse => return Err(OwnershipError::Stale),
                    LifecycleWatchAction::Replace => {}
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
    // formal: core — Renew every registered claim. | tokio watch | The registrations are read again under their lock before any confirmation. | ownership::lifecycle_confirmation_valid
    pub async fn renew_tracked_lifecycle_leases(&self) -> Result<(), OwnershipError> {
        self.renew_tracked_lifecycle_leases_inner(None).await
    }

    /// Renew only registered operations whose remaining lease TTL is at or
    /// below `renew_below_remaining` (or when wall-clock skew exceeds the
    /// lease duration, fail-safe to renewing). Avoids immediate write-lock
    /// contention on freshly admitted 5s operations while preserving first-tick
    /// renewal for operations claimed with <=3s remaining.
    // formal: core — Renew the registered claims that are due. | tokio watch | The registrations are read again under their lock before any confirmation. | ownership::lifecycle_confirmation_valid
    pub async fn renew_due_lifecycle_leases(
        &self,
        renew_below_remaining: Duration,
    ) -> Result<(), OwnershipError> {
        self.renew_tracked_lifecycle_leases_inner(Some(renew_below_remaining))
            .await
    }

    // formal: core — Renew the captured claims, check every reply and only then publish them under the member and map locks. | tokio clock and watch | Only a holder of the map lock writes a watch. | agent_ownership::readiness_rules::lifecycle_publication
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
                    let claim = {
                        let confirmed = entry.confirmed.borrow();
                        confirmed.clone()?
                    };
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
            let claim = submitted.get(&key);
            let repeated = accepted.contains_key(&key);
            let reply = lifecycle_reply(claim.is_some(), repeated);
            let (LifecycleReply::First | LifecycleReply::Repeated, Some(claim)) = (reply, claim)
            else {
                return Err(OwnershipError::Invalid(
                    "lifecycle renewal returned an unsubmitted resource".into(),
                ));
            };
            let max_step = ActiveOpLease::LEASE_DURATION.as_millis() as u64 - 1;
            let (claimed, returned) = (claim.frame(), renewed.frame());
            if !lifecycle_confirmation_valid(claimed, returned, repeated, max_step) {
                return Err(OwnershipError::Invalid(
                    "lifecycle renewal returned a different claim".into(),
                ));
            }
            accepted.insert(key, renewed);
        }

        let current = self.member_deadline.lock().unwrap();
        let member_ns = remaining_ns(*current, Instant::now());
        if !member_is_serving(member_ns, self.is_draining(), *self.failed.borrow()) {
            return Err(OwnershipError::Stale);
        }
        let mut active = self.lifecycle_claims.lock().unwrap();
        for (entry, claim) in captured {
            let key = (claim.resource, claim.resource_id.clone());
            let registration = active.get_mut(&key);
            let same_registration = registration
                .as_ref()
                .is_some_and(|known| known.watch.ptr_eq(&Arc::downgrade(&entry)));
            // The map lock above excludes every other writer of this watch.
            let same_claim = {
                let live = entry.confirmed.borrow();
                live.as_ref()
                    .is_some_and(|live| same_lifecycle_claim(claim.frame(), live.frame()))
            };
            let renewed = accepted.get(&(claim.resource, claim.resource_id.as_str()));
            let publication =
                lifecycle_publication(same_registration, same_claim, renewed.is_some());
            match (publication, registration, renewed) {
                (LifecyclePublication::Confirm, Some(registration), Some(&renewed)) => {
                    registration.last_confirmed = renewed.clone();
                    entry.confirmed.send_replace(Some(renewed.clone()));
                }
                (LifecyclePublication::Withdraw, ..) => {
                    entry.confirmed.send_replace(None);
                }
                _ => {}
            }
        }
        Ok(())
    }
}
