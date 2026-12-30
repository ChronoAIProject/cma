use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use crate::agent_ownership::cleanup_pacing::CleanupPacing;
pub use crate::agent_ownership::lease_operation::bounded;
use crate::agent_ownership::lease_operation::deadline_exceeded;
use crate::agent_ownership::{
    acquisition_locks,
    coordinator_lifecycle::{Lifecycle, LifecyclePort, LifecycleSignals},
    Slot,
};
use futures_util::{stream, StreamExt, TryStreamExt};
use cma_sandbox_adapter::owner_protocol::ReceiverPauseLookup;
use tokio::sync::{watch, Mutex, RwLock};
use tokio::time::Instant;

use super::{
    lease_operation::LeaseWrite, remaining_ns, AgentPlacementTarget, Authority, MaintenancePolicy,
    Member, Membership, OwnershipError, OwnershipLease, OwnershipStore, OwnershipToken,
    ReconciliationOwner, STORE_DEADLINE_MS,
};
use cma_types::AgentId;

pub use crate::agent_ownership::coordinator_reconciliation::ForeignReconciliationOwners;
use crate::agent_ownership::coordinator_reconciliation::{
    self, reconciliation_skips_allow_observation, ReconciliationSource,
};
use crate::ownership::{lease_span_is_live, preferred_reconciliation_defer};
#[path = "coordinator_acquisition.rs"]
mod acquisition;
#[path = "coordinator_activation.rs"]
mod activation;
#[path = "coordinator_batch_renewal.rs"]
mod batch;
pub use batch::{LifecycleLeaseClaim, LifecycleResource, TrackedLifecycleLease};
#[path = "coordinator_custody.rs"]
mod custody;
#[path = "coordinator_handoff.rs"]
mod handoff;
#[path = "coordinator_heartbeat.rs"]
mod heartbeat;
pub use heartbeat::{ConfirmedMembership, MembershipUpdate};
#[path = "coordinator_legacy_acquire.rs"]
mod legacy_acquire;
#[cfg(feature = "qualification-hooks")]
#[path = "coordinator_qualification.rs"]
mod qualification;
#[cfg(feature = "qualification-hooks")]
pub use qualification::{qualification_owner_digest, CapturedOwner, RenewalWindow};
#[path = "coordinator_renewal.rs"]
mod renewal;
#[cfg(test)]
#[path = "coordinator_renewal_tests.rs"]
mod renewal_tests;
#[path = "coordinator_retirement.rs"]
mod retirement;
#[path = "coordinator_retry.rs"]
mod retry;

type AcquiredWake = Arc<dyn Fn(&AgentId) + Send + Sync>;

/// One process incarnation. Membership or authority invariant loss revokes it;
/// an unavailable renewal cancels only its still-live captured Agent authority,
/// and an unavailable member heartbeat skips one tick while membership holds.
pub struct OwnershipCoordinator {
    pub instance_id: String,
    pub store: Arc<dyn OwnershipStore>,
    policy: MaintenancePolicy,
    capacity: usize,
    cleanup_slots: tokio::sync::Semaphore,
    owned: std::sync::Mutex<BTreeMap<AgentId, Slot<Authority, LeaseWrite>>>,
    #[cfg(feature = "qualification-hooks")]
    qualification_renewal: std::sync::OnceLock<Arc<dyn crate::agent_ownership::coordination::qualification::RenewalHook>>,
    acquisition: RwLock<()>,
    agent_acquisitions: acquisition_locks::AgentAcquisitionLocks,
    acquired_wake: std::sync::OnceLock<AcquiredWake>,
    pause_lookup: std::sync::OnceLock<Arc<dyn ReceiverPauseLookup>>,
    cancelled_cursor: AtomicUsize,
    handoff_cursor: AtomicUsize,
    member_deadline: Arc<std::sync::Mutex<Instant>>,
    membership_updates: watch::Sender<MembershipUpdate>,
    membership_sample_started: std::sync::Mutex<Instant>,
    membership_refresh: tokio::sync::Notify,
    skipped_heartbeats: AtomicU32,
    dependency_hold: AtomicBool,
    draining: AtomicBool,
    lifecycle: watch::Sender<Lifecycle>,
    retry: Mutex<super::heartbeat_retry::RetryState>,
    failed: watch::Sender<bool>,
    maintenance: Mutex<()>,
    batch_maintenance: bool,
    lifecycle_claims: batch::LifecycleClaims,
    pub(super) cleanup_pacing: CleanupPacing,
    registration: std::sync::Mutex<Option<Member>>,
    registered: AtomicBool,
}

impl OwnershipCoordinator {
    pub async fn register(
        store: Arc<dyn OwnershipStore>,
        member: Member,
    ) -> Result<Arc<Self>, OwnershipError> {
        Self::register_with_cleanup_pacing(store, member, false).await
    }

    pub async fn register_with_cleanup_pacing(
        store: Arc<dyn OwnershipStore>,
        member: Member,
        enabled: bool,
    ) -> Result<Arc<Self>, OwnershipError> {
        Self::register_with_policy(store, member, enabled, MaintenancePolicy::Legacy).await
    }

    pub async fn register_with_policy(
        store: Arc<dyn OwnershipStore>,
        member: Member,
        cleanup_pacing: bool,
        policy: MaintenancePolicy,
    ) -> Result<Arc<Self>, OwnershipError> {
        let coordinator = Self::prepare_with_policy(store, member, cleanup_pacing, policy);
        coordinator.activate().await?;
        Ok(coordinator)
    }

    pub fn contains_failures(&self) -> bool {
        self.policy == MaintenancePolicy::ContainFailures
    }

    // formal: blocked — Keep the atomic drain and watch samples before reading the clock and member deadline, then apply lease_span_is_live. | readiness_ends_at_the_confirmed_membership_deadline
    pub fn is_ready(&self) -> bool {
        !self.draining.load(Ordering::Acquire)
            && !*self.failed.borrow()
            && {
                let now = Instant::now();
                let deadline = self.member_deadline.lock().unwrap();
                lease_span_is_live(remaining_ns(*deadline, now))
            }
    }

    fn planned_legacy_stop(&self) -> bool {
        self.is_draining() && !self.contains_failures() && !*self.failed.borrow()
    }

    // formal: blocked — Take the clock sample under the member lock only for a planned legacy stop, then apply lease_span_is_live. | readiness_ends_at_the_confirmed_membership_deadline
    fn unexpired_planned_stop(&self) -> bool {
        let member = self.member_deadline.lock().unwrap();
        self.planned_legacy_stop() && lease_span_is_live(remaining_ns(*member, Instant::now()))
    }

    /// Expiry applies only to a previously confirmed membership.
    // formal: blocked — A registered member samples the clock before locking its deadline and interpreting expiry through lease_span_is_live. | readiness_ends_at_the_confirmed_membership_deadline
    pub fn membership_expired(&self) -> bool {
        self.is_registered()
            && {
                let now = Instant::now();
                let deadline = self.member_deadline.lock().unwrap();
                !lease_span_is_live(remaining_ns(*deadline, now))
            }
    }

    pub fn hold_new_ownership(&self, hold: bool) {
        let _deadline = self.member_deadline.lock().unwrap();
        self.dependency_hold.store(hold, Ordering::Release);
    }

    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    pub fn failure_signal(&self) -> watch::Receiver<bool> {
        self.failed.subscribe()
    }

    /// Notify local work after acquisition or confirmed release of a cancelled
    /// receiver. This is a scheduling hint and never grants authority.
    pub fn install_acquired_wake(&self, wake: AcquiredWake) {
        let _ = self.acquired_wake.set(wake);
    }

    pub fn install_pause_lookup(&self, lookup: Arc<dyn ReceiverPauseLookup>) {
        let _ = self.pause_lookup.set(lookup);
    }

    pub fn pause_lookup(&self) -> Option<&dyn ReceiverPauseLookup> {
        self.pause_lookup.get().map(Arc::as_ref)
    }

    pub(super) fn notify_ownership_change(&self, id: &AgentId) {
        if let Some(wake) = self.acquired_wake.get() {
            wake(id);
        }
    }

    pub async fn maintenance_stopped(&self) {
        let _ = self
            .lifecycle
            .subscribe()
            .wait_for(|state| *state != Lifecycle::Serving)
            .await;
    }

    /// Skip preflight while a lease write runs. Completed or terminated
    /// attempts must reach settlement, even on a skipped heartbeat.
    pub fn new_acquisition_deferred(&self, id: &AgentId) -> bool {
        match self.owned.lock().unwrap().get(id) {
            Some(slot) => slot
                .acquisition
                .as_ref()
                .is_some_and(|write| write.running()),
            None => self.skipped_heartbeats.load(Ordering::Acquire) > 0,
        }
    }

    /// Returns existing current authority. A new acquisition is declined with
    /// None, without a store call, while the latest heartbeat tick was skipped.
    pub async fn acquire(&self, id: &AgentId) -> Result<Option<Arc<Authority>>, OwnershipError> {
        self.acquire_at(id, None).await
    }

    /// Acquire an Agent named by a validated persisted parent placement.
    pub async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        self.acquire_at(&target.agent_id, Some(target)).await
    }

    async fn acquire_at(
        &self,
        id: &AgentId,
        target: Option<&AgentPlacementTarget>,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if self.contains_failures() {
            self.acquire_contained(id, target, false, None).await
        } else {
            self.acquire_legacy(id, target).await
        }
    }

    /// An addressed request can arrive after a grant commits and before the
    /// acquiring task publishes it locally. Join that task without a new write.
    pub async fn acquire_for_relay(
        &self,
        id: &AgentId,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if self.contains_failures() {
            self.acquire_contained(id, None, true, None).await
        } else {
            self.acquire_legacy(id, None).await
        }
    }

    /// Resolve local authority for an observed owner and correlate any refusal
    /// with the request hash supplied by the caller.
    pub async fn acquire_observed_owner(
        &self,
        id: &AgentId,
        token: &OwnershipToken,
        request_sha256: &str,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        let acquire = async {
            if self.contains_failures() {
                self.acquire_contained(id, None, true, Some(token)).await
            } else {
                self.acquire_legacy(id, None).await
            }
        };
        if !request_sha256.is_empty()
            && token.agent_id == *id
            && self.store.receiver_diagnostics_enabled()
        {
            super::receiver_diagnostics::trace_acquisition(token, request_sha256, acquire).await
        } else {
            acquire.await
        }
    }

    pub async fn acquire_observed_target(
        &self,
        target: &AgentPlacementTarget,
        token: &OwnershipToken,
        request_sha256: &str,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if token.agent_id != target.agent_id {
            return Err(OwnershipError::Stale);
        }
        let acquire = self.acquire_target(target);
        if self.store.receiver_diagnostics_enabled() {
            super::receiver_diagnostics::trace_acquisition(token, request_sha256, acquire).await
        } else {
            acquire.await
        }
    }

    pub async fn owned(&self) -> Vec<Arc<Authority>> {
        self.owned
            .lock()
            .unwrap()
            .values()
            .filter_map(|slot| slot.authority.clone())
            .collect()
    }

    pub async fn local(&self, id: &AgentId) -> Option<Arc<Authority>> {
        if !self.is_ready() {
            return None;
        }
        self.owned
            .lock()
            .unwrap()
            .get(id)
            .and_then(|slot| slot.authority.as_ref())
            .filter(|authority| authority.is_current())
            .cloned()
    }

    /// A successful renewal never revives an authority already cancelled locally.
    /// Returns cooperative handoff candidates; callers may defer busy Agents.
    /// A skipped heartbeat tick renews nothing and returns no candidates.
    pub async fn maintain(&self) -> Result<Vec<Arc<Authority>>, OwnershipError> {
        if self.contains_failures() {
            return self.maintain_step().await.map(|step| match step {
                super::MaintenanceStep::Confirmed { hints, .. } => hints,
                super::MaintenanceStep::RetryAt(_) | super::MaintenanceStep::Draining => Vec::new(),
            });
        }
        match self.maintain_legacy_confirmed().await? {
            Some(hints) => Ok(hints),
            None => Ok(Vec::new()),
        }
    }

    async fn maintain_inner(&self) -> Result<Option<Vec<Arc<Authority>>>, OwnershipError> {
        let Some(heartbeat) = self.refresh_membership(|_| Ok(())).await? else {
            return Ok(None);
        };
        let heartbeat::RenewalHeartbeat {
            started,
            membership,
            member_deadline,
        } = &heartbeat;
        let owned: Vec<_> = self
            .owned
            .lock()
            .unwrap()
            .values()
            .filter_map(|slot| slot.authority.clone())
            .collect();
        if self.batch_maintenance {
            self.renew_all(&owned, &heartbeat, None).await?;
        } else {
            // Lightweight stores can implement the individual port for tests.
            let now_ms = membership.now_ms;
            let renewals = stream::iter(owned.clone())
                .map(
                    |authority| async move { self.renew_owned(&authority, *started, now_ms).await },
                )
                .buffer_unordered(4)
                .try_collect::<Vec<_>>();
            tokio::select! {
                biased;
                _ = tokio::time::sleep_until(*member_deadline) => {
                    return Err(self.maintenance_error("member_batch_deadline", None, OwnershipError::Stale));
                }
                result = renewals => { result?; }
            }
        }
        if !self.is_ready() {
            if self.unexpired_planned_stop() {
                return Ok(None);
            }
            return Err(self.maintenance_error("member_completion", None, OwnershipError::Stale));
        }
        let handoffs = self.handoff_hints(owned, membership)?;
        if !self.is_ready() {
            if self.unexpired_planned_stop() {
                return Ok(None);
            }
            return Err(self.maintenance_error(
                "member_return_deadline",
                None,
                OwnershipError::Stale,
            ));
        }
        Ok(Some(handoffs))
    }

    // The consumer may defer busy turns. Resume after the last offered
    // authority so those same turns cannot monopolize every heartbeat.
    fn handoff_hints(
        &self,
        owned: Vec<Arc<Authority>>,
        membership: &Membership,
    ) -> Result<Vec<Arc<Authority>>, OwnershipError> {
        let mut hints = Vec::new();
        let count = owned.len();
        let start = self.handoff_cursor.load(Ordering::Relaxed) % count.max(1);
        for offset in 0..count {
            let index = (start + offset) % count;
            let authority = &owned[index];
            if !authority.is_current() || authority.is_retiring() {
                continue;
            }
            if self.handoff_preferred_elsewhere(authority, membership)? {
                hints.push(authority.clone());
                if hints.len() == 4 {
                    self.handoff_cursor.store(index + 1, Ordering::Relaxed);
                    break;
                }
            }
        }
        Ok(hints)
    }

    fn handoff_preferred_elsewhere(
        &self,
        authority: &Authority,
        membership: &Membership,
    ) -> Result<bool, OwnershipError> {
        let Some(placement) = self.store.parent_placement() else {
            return Ok(false);
        };
        let target = authority.placement_target().ok_or(OwnershipError::Stale)?;
        let preferred = placement.preferred_member(&target.sandbox_id, membership)?;
        Ok(preferred.is_some_and(|preferred| {
            preferred.instance_id != self.instance_id && preferred.can_claim(membership.now_ms)
        }))
    }

    /// Select cleanup at consumption time: the renewal watch may discard
    /// intermediate candidate sets while receiver IO is blocked.
    pub async fn cancelled_receivers(&self) -> Vec<Arc<Authority>> {
        let owned = self.owned.lock().unwrap();
        let cancelled: Vec<_> = owned
            .values()
            .filter_map(|slot| slot.authority.as_ref())
            .filter(|a| {
                if self.contains_failures() {
                    a.retirement_pending()
                } else {
                    a.receiver_cancelled()
                }
            })
            .collect();
        if cancelled.is_empty() {
            return Vec::new();
        }
        let start = self.cancelled_cursor.fetch_add(4, Ordering::Relaxed) % cancelled.len();
        (0..cancelled.len().min(4))
            .map(|index| cancelled[(start + index) % cancelled.len()].clone())
            .collect()
    }

    fn maintenance_error(
        &self,
        stage: &'static str,
        authority: Option<&Authority>,
        error: OwnershipError,
    ) -> OwnershipError {
        use sha2::{Digest, Sha256};
        let instance_sha256 = format!("{:x}", Sha256::digest(self.instance_id.as_bytes()));
        let agent_sha256 = authority
            .map(|a| format!("{:x}", Sha256::digest(a.token.agent_id.as_str().as_bytes())));
        let reason = renewal::error_reason(&error);
        tracing::error!(target: "layer2_core::agent_ownership::coordinator", stage, scope = "process", reason, %instance_sha256, ?agent_sha256,
            epoch = authority.map(|a| a.token.epoch),
            receiver_cancelled = authority.is_some_and(Authority::receiver_cancelled),
            "Ownership maintenance operation failed");
        error
    }
}

// formal: blocked — The legacy AgentId-bearing token is borrowed into the runner identity. | active_stale_protocol_invalid_token_and_deadline_errors_are_fatal
fn require_same_token(
    token: &OwnershipToken,
    lease: &OwnershipLease,
) -> Result<(), OwnershipError> {
    if crate::ownership::same_owner(token.identity(), lease.token.identity()) {
        Ok(())
    } else {
        Err(OwnershipError::Stale)
    }
}

// formal: blocked — Tokio Instant applies the verified store lifetime and observes the local cutoff. | ownership_deadline_rejects_zero_overflow_and_elapsed_local_time
fn deadline(started: Instant, now_ms: i64, expires_ms: i64) -> Result<Instant, OwnershipError> {
    let remaining = crate::ownership::renewal_lifetime_ms(now_ms, expires_ms)
        .ok_or(OwnershipError::Stale)?;
    let until = started
        .checked_add(Duration::from_millis(remaining))
        .ok_or(OwnershipError::Stale)?;
    if until <= Instant::now() {
        Err(OwnershipError::Stale)
    } else {
        Ok(until)
    }
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn ownership_deadline_rejects_zero_overflow_and_elapsed_local_time() {
    let started = Instant::now();
    let future = started + Duration::from_millis(1);
    assert_eq!(deadline(started, 99, 100), Ok(future));
    assert_eq!(deadline(started, 100, 100), Err(OwnershipError::Stale));
    assert_eq!(
        deadline(started, i64::MIN, i64::MAX),
        Err(OwnershipError::Stale),
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    assert_eq!(deadline(started, 99, 100), Err(OwnershipError::Stale));
}

impl ReconciliationSource for OwnershipCoordinator {
    fn reconciliation_observation_ready(&self) -> bool {
        self.is_ready()
            && reconciliation_skips_allow_observation(
                self.skipped_heartbeats.load(Ordering::Acquire),
            )
    }

    fn untracked_candidates<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
    ) -> BTreeSet<AgentId> {
        // Ordinary acquisition handles every tracked slot, including revoked
        // authorities and unresolved cancelled receivers.
        let owned = self.owned.lock().unwrap();
        candidates
            .into_iter()
            .filter(|id| !owned.contains_key(*id))
            .cloned()
            .collect()
    }

    async fn reconciliation_owners(
        &self,
        ids: &[&AgentId],
    ) -> Result<Vec<ReconciliationOwner>, OwnershipError> {
        self.store.reconciliation_owners(ids).await
    }

    fn has_tracked_slot(&self, id: &AgentId) -> bool {
        self.owned.lock().unwrap().contains_key(id)
    }
}

impl OwnershipCoordinator {
    /// An unowned Agent only needs its preferred member to check the
    /// queued prompt. This scheduling hint never authorizes a claim.
    // formal: blocked — Retain the placement read, owned-slot guard, and observed clock. | foreign_prompt_preference_obeys_capacity_and_exact_view_expiry
    pub fn defer_unowned_prompt(&self, id: &AgentId, parent: &cma_types::SandboxId) -> bool {
        let Some(placement) = self.store.parent_placement() else {
            return false;
        };
        if !self.reconciliation_observation_ready() || self.owned.lock().unwrap().contains_key(id) {
            return false;
        }
        let updates = self.membership_updates.borrow();
        let MembershipUpdate::Confirmed(view) = &*updates else {
            return false;
        };
        let now = Instant::now();
        if !lease_span_is_live(remaining_ns(view.valid_until, now)) {
            return false;
        }
        let elapsed = now
            .saturating_duration_since(view.sample_started_at)
            .as_millis() as i64;
        preferred_reconciliation_defer(
            placement.preferred_member(parent, &view.membership),
            &self.instance_id,
            view.membership.now_ms,
            elapsed,
        )
    }

    pub async fn observe_foreign_reconciliation_owners<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
    ) -> ForeignReconciliationOwners {
        self.observe_page_owners(candidates, None).await
    }

    pub async fn observe_page_owners<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
        observed: Option<(Instant, Vec<ReconciliationOwner>)>,
    ) -> ForeignReconciliationOwners {
        coordinator_reconciliation::observe_page_owners(
            self,
            &self.instance_id,
            candidates,
            observed,
        )
        .await
    }

    pub fn defer_reconciliation_for_foreign_owner(
        &self,
        owners: &mut ForeignReconciliationOwners,
        id: &AgentId,
    ) -> bool {
        self.foreign_reconciliation_defer_until(owners, id)
            .is_some()
    }

    pub fn foreign_reconciliation_defer_until(
        &self,
        owners: &mut ForeignReconciliationOwners,
        id: &AgentId,
    ) -> Option<Instant> {
        coordinator_reconciliation::foreign_reconciliation_defer_until(self, owners, id)
    }
}

impl LifecyclePort for OwnershipCoordinator {
    type Authority = Authority;

    fn withdraw_membership(&self) {
        OwnershipCoordinator::withdraw_membership(self);
    }

    fn contains_failures(&self) -> bool {
        OwnershipCoordinator::contains_failures(self)
    }

    async fn prepare_drain(&self, until: Instant) -> Result<(), OwnershipError> {
        OwnershipCoordinator::prepare_drain(self, until).await
    }

    async fn owned(&self) -> Vec<Arc<Authority>> {
        OwnershipCoordinator::owned(self).await
    }

    fn revoke_authority(&self, authority: &Authority, reason: &'static str) {
        authority.revoke_for(reason);
    }

    fn revoke_retained(&self, reason: &'static str) {
        for authority in self
            .owned
            .lock()
            .unwrap()
            .values()
            .filter_map(|slot| slot.authority.as_ref())
        {
            authority.revoke_for(reason);
        }
    }
}

impl OwnershipCoordinator {
    fn lifecycle_signals(&self) -> LifecycleSignals<'_> {
        LifecycleSignals {
            member_deadline: &self.member_deadline,
            draining: &self.draining,
            failed: &self.failed,
            lifecycle: &self.lifecycle,
        }
    }

    pub fn stop_admission(&self) {
        self.lifecycle_signals().stop_admission(self);
    }

    pub async fn begin_drain(&self) -> Vec<Arc<Authority>> {
        self.lifecycle_signals().begin_drain(self).await
    }

    pub async fn fail(&self) {
        self.lifecycle_signals().fail(self);
    }
}
