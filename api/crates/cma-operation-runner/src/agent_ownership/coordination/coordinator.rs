use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use crate::agent_ownership::cleanup_pacing::CleanupPacing;
use crate::agent_ownership::coordinator_rules::{
    acquisition_is_deferred, acquisition_is_traced, another_member_is_preferred, cleanup_is_due,
    failures_are_contained, handoff_is_considered, local_authority_counts, maintenance_point,
    rotation_index, MaintenancePoint,
};
use crate::agent_ownership::effect_owner_rules::owner_covers;
pub use crate::agent_ownership::lease_operation::bounded;
use crate::agent_ownership::lease_operation::deadline_exceeded;
use crate::agent_ownership::maintenance_rules::member_is_serving;
use crate::agent_ownership::member_view_rules::page_is_full;
use crate::agent_ownership::readiness_rules::{
    agent_is_untracked, maintenance_has_ended, membership_has_expired, planned_stop_is_live,
    prompt_may_wait, sample_age_ms,
};
use crate::agent_ownership::{
    acquisition_locks,
    coordinator_lifecycle::{Lifecycle, LifecyclePort, LifecycleSignals},
    Slot,
};
use futures_util::{stream, StreamExt, TryStreamExt};
use layer3_adapter::owner_protocol::ReceiverPauseLookup;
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
    self, reconciliation_is_observed, ReconciliationSource,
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
#[cfg_attr(
    not(feature = "qualification-hooks"),
    doc = r#"
The renewal hook installer is available only with the qualification feature.

```compile_fail,E0599
use cma_operation_runner::agent_ownership::OwnershipCoordinator;

let _ = OwnershipCoordinator::attach_qualification_renewal;
```
"#
)]
pub struct OwnershipCoordinator {
    pub instance_id: String,
    pub store: Arc<dyn OwnershipStore>,
    policy: MaintenancePolicy,
    capacity: usize,
    cleanup_slots: tokio::sync::Semaphore,
    owned: std::sync::Mutex<BTreeMap<AgentId, Slot<Authority, LeaseWrite>>>,
    #[cfg(feature = "qualification-hooks")]
    qualification_renewal: std::sync::OnceLock<
        Arc<dyn crate::agent_ownership::coordination::qualification::RenewalHook>,
    >,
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
    // formal: core — Prepare and activate without cleanup pacing. | agent_ownership::local_custody_rules::activation_start
    pub async fn register(
        store: Arc<dyn OwnershipStore>,
        member: Member,
    ) -> Result<Arc<Self>, OwnershipError> {
        Self::register_with_cleanup_pacing(store, member, false).await
    }

    // formal: core — Prepare and activate under the legacy failure policy. | agent_ownership::local_custody_rules::activation_start
    pub async fn register_with_cleanup_pacing(
        store: Arc<dyn OwnershipStore>,
        member: Member,
        enabled: bool,
    ) -> Result<Arc<Self>, OwnershipError> {
        Self::register_with_policy(store, member, enabled, MaintenancePolicy::Legacy).await
    }

    // formal: core — Prepare the member and return it only once it is active. | agent_ownership::local_custody_rules::activation_start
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

    // formal: core — Read the fixed policy of the process. | agent_ownership::coordinator_rules::failures_are_contained
    pub fn contains_failures(&self) -> bool {
        failures_are_contained(self.policy)
    }

    // formal: core — Sample the drain, the failure, the clock and then the member lease. | tokio clock and watch | The answer holds for the instant of the clock sample. | agent_ownership::maintenance_rules::member_is_serving
    pub fn is_ready(&self) -> bool {
        let draining = self.draining.load(Ordering::Acquire);
        let failed = *self.failed.borrow();
        let now = Instant::now();
        let deadline = *self.member_deadline.lock().unwrap();
        member_is_serving(remaining_ns(deadline, now), draining, failed)
    }

    // formal: core — Sample the drain, the policy, the failure and the clock under the member lock. | tokio clock and watch | A drain starts only under the same lock. | agent_ownership::readiness_rules::planned_stop_is_live
    fn unexpired_planned_stop(&self) -> bool {
        let member = self.member_deadline.lock().unwrap();
        let draining = self.is_draining();
        let contained = self.contains_failures();
        let failed = *self.failed.borrow();
        let member_ns = remaining_ns(*member, Instant::now());
        planned_stop_is_live(draining, contained, failed, member_ns)
    }

    /// Expiry applies only to a previously confirmed membership.
    // formal: core — Sample the clock and the member lease only after the registration. | tokio clock and watch | A registration is never withdrawn. | agent_ownership::readiness_rules::membership_has_expired
    pub fn membership_expired(&self) -> bool {
        let registered = self.is_registered().then(|| {
            let now = Instant::now();
            let deadline = *self.member_deadline.lock().unwrap();
            remaining_ns(deadline, now)
        });
        membership_has_expired(registered)
    }

    // formal: no decision — Publish the hold under the member lock.
    pub fn hold_new_ownership(&self, hold: bool) {
        let _deadline = self.member_deadline.lock().unwrap();
        self.dependency_hold.store(hold, Ordering::Release);
    }

    // formal: no decision — Read the drain flag.
    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    // formal: no decision — Return a new receiver of the failure watch.
    pub fn failure_signal(&self) -> watch::Receiver<bool> {
        self.failed.subscribe()
    }

    /// Notify local work after acquisition or confirmed release of a cancelled
    /// receiver. This is a scheduling hint and never grants authority.
    // formal: no decision — Set the wake once.
    pub fn install_acquired_wake(&self, wake: AcquiredWake) {
        let _ = self.acquired_wake.set(wake);
    }

    // formal: no decision — Set the lookup once.
    pub fn install_pause_lookup(&self, lookup: Arc<dyn ReceiverPauseLookup>) {
        let _ = self.pause_lookup.set(lookup);
    }

    // formal: no decision — Borrow the lookup if one is set.
    pub fn pause_lookup(&self) -> Option<&dyn ReceiverPauseLookup> {
        self.pause_lookup.get().map(Arc::as_ref)
    }

    // formal: blocked — Call the wake if one is set. | OnceLock and Fn | The wake is a hint and grants no authority. | distinct_agents_acquire_concurrently_without_blocking_each_other_and_fire_wake
    pub(super) fn notify_ownership_change(&self, id: &AgentId) {
        if let Some(wake) = self.acquired_wake.get() {
            wake(id);
        }
    }

    // formal: core — Read each published state until one ends the maintenance. | tokio watch | A closed watch ends the wait too. The watch is awaited only while the state goes on, so the two ends are never both asked. | agent_ownership::readiness_rules::maintenance_has_ended
    pub async fn maintenance_stopped(&self) {
        let mut lifecycle = self.lifecycle.subscribe();
        loop {
            let state = *lifecycle.borrow_and_update();
            if maintenance_has_ended(state) || lifecycle.changed().await.is_err() {
                return;
            }
        }
    }

    /// Skip preflight while a lease write runs. Completed or terminated
    /// attempts must reach settlement, even on a skipped heartbeat.
    // formal: core — Read the write of the tracked slot under the map lock and the count of skipped heartbeats. | agent_ownership::coordinator_rules::acquisition_is_deferred
    pub fn new_acquisition_deferred(&self, id: &AgentId) -> bool {
        let owned = self.owned.lock().unwrap();
        let write_runs = owned.get(id).map(|slot| {
            slot.acquisition
                .as_ref()
                .is_some_and(|write| write.running())
        });
        let skipped = self.skipped_heartbeats.load(Ordering::Acquire);
        acquisition_is_deferred(write_runs, skipped)
    }

    /// Returns existing current authority. A new acquisition is declined with
    /// None, without a store call, while the latest heartbeat tick was skipped.
    // formal: core — Acquire without a named placement. | agent_ownership::coordinator_rules::failures_are_contained
    pub async fn acquire(&self, id: &AgentId) -> Result<Option<Arc<Authority>>, OwnershipError> {
        self.acquire_at(id, None).await
    }

    /// Acquire an Agent named by a validated persisted parent placement.
    // formal: core — Acquire the Agent of a validated placement. | agent_ownership::coordinator_rules::failures_are_contained
    pub async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        self.acquire_at(&target.agent_id, Some(target)).await
    }

    // formal: core — Take the acquisition path of the failure policy. | agent_ownership::coordinator_rules::failures_are_contained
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
    // formal: core — Join a running acquisition with contained failures, or acquire on the legacy path. | agent_ownership::coordinator_rules::failures_are_contained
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
    // formal: core — Join the observed owner and trace a refusal only for a named request. | agent_ownership::coordinator_rules::acquisition_is_traced
    pub async fn acquire_observed_owner(
        &self,
        id: &AgentId,
        token: &OwnershipToken,
        request_sha256: &str,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        let acquire = self.join_observed_owner(id, token);
        let same = token.agent_id == *id;
        let enabled = same && self.store.receiver_diagnostics_enabled();
        if acquisition_is_traced(request_sha256.len(), same, enabled) {
            super::receiver_diagnostics::trace_acquisition(token, request_sha256, acquire).await
        } else {
            acquire.await
        }
    }

    // formal: core — Join the running acquisition of the observed owner, or acquire on the legacy path. | agent_ownership::coordinator_rules::failures_are_contained
    async fn join_observed_owner(
        &self,
        id: &AgentId,
        token: &OwnershipToken,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if self.contains_failures() {
            self.acquire_contained(id, None, true, Some(token)).await
        } else {
            self.acquire_legacy(id, None).await
        }
    }

    // formal: core — Refuse an owner of another Agent, then acquire the named placement. | diagnostics switch | The switch only adds a record of a refusal. | agent_ownership::effect_owner_rules::owner_covers
    pub async fn acquire_observed_target(
        &self,
        target: &AgentPlacementTarget,
        token: &OwnershipToken,
        request_sha256: &str,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if !owner_covers(Some(token.agent_id.as_str()), target.agent_id.as_str()) {
            return Err(OwnershipError::Stale);
        }
        let acquire = self.acquire_target(target);
        if self.store.receiver_diagnostics_enabled() {
            super::receiver_diagnostics::trace_acquisition(token, request_sha256, acquire).await
        } else {
            acquire.await
        }
    }

    // formal: no decision — Clone every retained authority under the map lock.
    pub async fn owned(&self) -> Vec<Arc<Authority>> {
        let owned = self.owned.lock().unwrap();
        owned
            .values()
            .filter_map(|slot| slot.authority.clone())
            .collect()
    }

    // formal: core — Look up the authority of the Agent under the map lock and read its validity. | agent_ownership::coordinator_rules::local_authority_counts
    pub async fn local(&self, id: &AgentId) -> Option<Arc<Authority>> {
        let serving = self.is_ready();
        if !serving {
            return None;
        }
        let owned = self.owned.lock().unwrap();
        let slot = owned.get(id)?;
        let authority = slot.authority.as_ref()?;
        let current = authority.is_current();
        local_authority_counts(serving, current).then(|| Arc::clone(authority))
    }

    /// A successful renewal never revives an authority already cancelled locally.
    /// Returns cooperative handoff candidates; callers may defer busy Agents.
    /// A skipped heartbeat tick renews nothing and returns no candidates.
    // formal: core — Run the step of the failure policy and return only the hints of a confirmed one. | agent_ownership::coordinator_rules::failures_are_contained
    pub async fn maintain(&self) -> Result<Vec<Arc<Authority>>, OwnershipError> {
        if self.contains_failures() {
            let step = self.maintain_step().await?;
            return Ok(match step {
                super::MaintenanceStep::Confirmed { hints, .. } => hints,
                super::MaintenanceStep::RetryAt(_) | super::MaintenanceStep::Draining => Vec::new(),
            });
        }
        match self.maintain_legacy_confirmed().await? {
            Some(hints) => Ok(hints),
            None => Ok(Vec::new()),
        }
    }

    // formal: core — Renew every owner before the member deadline, then check the member before and after the handoff hints. | tokio clock and watch | The timer ends the renewals at the member deadline. | agent_ownership::coordinator_rules::maintenance_point
    async fn maintain_inner(&self) -> Result<Option<Vec<Arc<Authority>>>, OwnershipError> {
        let Some(heartbeat) = self.refresh_membership(|_| Ok(())).await? else {
            return Ok(None);
        };
        let heartbeat::RenewalHeartbeat {
            started,
            membership,
            member_deadline,
        } = &heartbeat;
        let owned: Vec<_> = {
            let slots = self.owned.lock().unwrap();
            slots
                .values()
                .filter_map(|slot| slot.authority.clone())
                .collect()
        };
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
        match self.maintenance_checkpoint() {
            MaintenancePoint::Continue => {}
            MaintenancePoint::Stop => return Ok(None),
            MaintenancePoint::Fail => {
                return Err(self.maintenance_error(
                    "member_completion",
                    None,
                    OwnershipError::Stale,
                ))
            }
        }
        let handoffs = self.handoff_hints(owned, membership)?;
        match self.maintenance_checkpoint() {
            MaintenancePoint::Continue => Ok(Some(handoffs)),
            MaintenancePoint::Stop => Ok(None),
            MaintenancePoint::Fail => {
                Err(self.maintenance_error("member_return_deadline", None, OwnershipError::Stale))
            }
        }
    }

    // formal: core — Sample readiness, and the planned stop only if the member no longer serves. | tokio clock and watch | Each sample reads the clock under the member lock. The planned stop is read only after a no, which is passed forward; the rule decides from both answers. | agent_ownership::coordinator_rules::maintenance_point
    fn maintenance_checkpoint(&self) -> MaintenancePoint {
        let serving = self.is_ready();
        let planned = !serving && self.unexpired_planned_stop();
        maintenance_point(serving, planned)
    }

    // The consumer may defer busy turns. Resume after the last offered
    // authority so those same turns cannot monopolize every heartbeat.
    // formal: core — Walk the owners once from the cursor and stop after four hints. | atomic cursor | The next pass resumes after the last hint. | agent_ownership::coordinator_rules::rotation_index
    fn handoff_hints(
        &self,
        owned: Vec<Arc<Authority>>,
        membership: &Membership,
    ) -> Result<Vec<Arc<Authority>>, OwnershipError> {
        let mut hints = Vec::new();
        let count = owned.len();
        let start = self.handoff_cursor.load(Ordering::Relaxed) % count.max(1);
        for offset in 0..count {
            let Some(index) = rotation_index(start, offset, count) else {
                break;
            };
            let authority = &owned[index];
            let current = authority.is_current();
            let retiring = authority.is_retiring();
            if !handoff_is_considered(current, retiring) {
                continue;
            }
            if self.handoff_preferred_elsewhere(authority, membership)? {
                hints.push(authority.clone());
                if page_is_full(hints.len(), 4) {
                    self.handoff_cursor.store(index + 1, Ordering::Relaxed);
                    break;
                }
            }
        }
        Ok(hints)
    }

    // formal: core — Ask the placement for the preferred member and compare it with this one. | placement port | Without a placement nobody is preferred. | agent_ownership::coordinator_rules::another_member_is_preferred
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
        let preferred = preferred.map(|member| {
            let can_claim = member.can_claim(membership.now_ms);
            (member.instance_id.as_str(), can_claim)
        });
        Ok(another_member_is_preferred(preferred, &self.instance_id))
    }

    /// Select cleanup at consumption time: the renewal watch may discard
    /// intermediate candidate sets while receiver IO is blocked.
    // formal: core — Collect the owners that need cleanup under the map lock and return up to four from the cursor. | atomic cursor | The next pass starts four entries later. The policy picks one of the two reads, never both, and the rule decides from the policy and that read. | agent_ownership::coordinator_rules::cleanup_is_due
    pub async fn cancelled_receivers(&self) -> Vec<Arc<Authority>> {
        let contained = self.contains_failures();
        let owned = self.owned.lock().unwrap();
        let mut cancelled = Vec::new();
        for slot in owned.values() {
            let Some(authority) = slot.authority.as_ref() else {
                continue;
            };
            // Reading a pending retirement records an expiry, so read it only
            // under the policy that uses it.
            let pending = contained && authority.retirement_pending();
            let receiver = !contained && authority.receiver_cancelled();
            if cleanup_is_due(contained, pending, receiver) {
                cancelled.push(authority);
            }
        }
        let count = cancelled.len();
        if count == 0 {
            return Vec::new();
        }
        let start = self.cancelled_cursor.fetch_add(4, Ordering::Relaxed) % count;
        let mut page = Vec::new();
        for offset in 0..count.min(4) {
            let Some(index) = rotation_index(start, offset, count) else {
                break;
            };
            page.push(Arc::clone(cancelled[index]));
        }
        page
    }

    // formal: core — Record the failed step with the name of its error and return the error. | tracing | The record carries digests and fixed names only. | agent_ownership::maintenance_rules::error_reason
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
    let remaining =
        crate::ownership::renewal_lifetime_ms(now_ms, expires_ms).ok_or(OwnershipError::Stale)?;
    let until = started
        .checked_add(Duration::from_millis(remaining))
        .ok_or(OwnershipError::Stale)?;
    if !lease_span_is_live(remaining_ns(until, Instant::now())) {
        Err(OwnershipError::Stale)
    } else {
        Ok(until)
    }
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn maintenance_stopped_waits_until_the_process_leaves_serving() {
    let store = super::test_support::MemoryOwnershipStore::default();
    let member = Member {
        instance_id: "member".into(),
        protocol: super::PROTOCOL_VERSION,
        relay_address: "http://member:8080".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 256,
    };
    let coordinator = OwnershipCoordinator::prepare(Arc::new(store), member);
    let wait = Duration::from_millis(1);
    let stopped = tokio::time::timeout(wait, coordinator.maintenance_stopped());
    assert!(stopped.await.is_err());
    coordinator.stop_admission();
    let stopped = tokio::time::timeout(wait, coordinator.maintenance_stopped());
    assert!(stopped.await.is_ok());
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn a_slot_without_a_current_authority_stays_tracked() {
    let store = super::test_support::MemoryOwnershipStore::default();
    let member = Member {
        instance_id: "member".into(),
        protocol: super::PROTOCOL_VERSION,
        relay_address: "http://member:8080".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 256,
    };
    let coordinator = OwnershipCoordinator::register(Arc::new(store), member)
        .await
        .unwrap();
    let (held, free) = (AgentId("held".into()), AgentId("free".into()));
    let authority = coordinator.acquire(&held).await.unwrap().unwrap();
    authority.revoke();
    assert!(!authority.is_current());
    let untracked = coordinator.untracked_candidates([&held, &free]);
    assert_eq!(untracked, BTreeSet::from([free]));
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
    // formal: core — Sample readiness, then the count of skipped heartbeats. | agent_ownership::coordinator_reconciliation::reconciliation_is_observed
    fn reconciliation_observation_ready(&self) -> bool {
        let serving = self.is_ready();
        reconciliation_is_observed(serving, self.skipped_heartbeats.load(Ordering::Acquire))
    }

    // formal: core — Look up the slot of each candidate under one map lock and keep the untracked ones. | BTreeMap | A slot counts whatever it holds. | agent_ownership::readiness_rules::agent_is_untracked
    fn untracked_candidates<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
    ) -> BTreeSet<AgentId> {
        // Ordinary acquisition handles every tracked slot, including revoked
        // authorities and unresolved cancelled receivers.
        let owned = self.owned.lock().unwrap();
        let mut untracked = BTreeSet::new();
        for id in candidates {
            let slot = owned.get_key_value(id).map(|(held, _)| held.as_str());
            if agent_is_untracked(id.as_str(), slot) {
                untracked.insert(id.clone());
            }
        }
        untracked
    }

    // formal: no decision — Read the owners from the store.
    async fn reconciliation_owners(
        &self,
        ids: &[&AgentId],
    ) -> Result<Vec<ReconciliationOwner>, OwnershipError> {
        self.store.reconciliation_owners(ids).await
    }

    // formal: no decision — Ask the slot map for the Agent.
    fn has_tracked_slot(&self, id: &AgentId) -> bool {
        self.owned.lock().unwrap().contains_key(id)
    }
}

impl OwnershipCoordinator {
    /// An unowned Agent only needs its preferred member to check the
    /// queued prompt. This scheduling hint never authorizes a claim.
    // formal: core — Read the placement, the readiness, the slot and the confirmed view, then ask for the preferred member. | tokio clock and watch | The view stays borrowed until the answer. | agent_ownership::readiness_rules::prompt_may_wait
    pub fn defer_unowned_prompt(&self, id: &AgentId, parent: &cma_types::SandboxId) -> bool {
        let placement = self.store.parent_placement();
        let observing = self.reconciliation_observation_ready();
        let tracked = self.has_tracked_slot(id);
        let updates = self.membership_updates.borrow();
        let view = match &*updates {
            MembershipUpdate::Confirmed(view) => Some(view),
            MembershipUpdate::Unavailable { .. } => None,
        };
        let now = Instant::now();
        let view_ns = view.map(|view| remaining_ns(view.valid_until, now));
        if !prompt_may_wait(placement.is_some(), observing, tracked, view_ns) {
            return false;
        }
        let (Some(placement), Some(view)) = (placement, view) else {
            return false;
        };
        let elapsed = now.saturating_duration_since(view.sample_started_at);
        let elapsed = sample_age_ms(elapsed.as_millis());
        preferred_reconciliation_defer(
            placement.preferred_member(parent, &view.membership),
            &self.instance_id,
            view.membership.now_ms,
            elapsed,
        )
    }

    // formal: core — Observe the owners of one page without an earlier read. | ownership::reconciliation_owner_lifetime
    pub async fn observe_foreign_reconciliation_owners<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
    ) -> ForeignReconciliationOwners {
        self.observe_page_owners(candidates, None).await
    }

    // formal: core — Observe the owners of one page for this member. | ownership::reconciliation_owner_lifetime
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

    // formal: blocked — Report whether the consumed observation still has a cutoff. | tokio clock | The slot map and the clock are read after the observation is consumed. | reconciliation_owner_page_rechecks_expiry_and_local_slots
    pub fn defer_reconciliation_for_foreign_owner(
        &self,
        owners: &mut ForeignReconciliationOwners,
        id: &AgentId,
    ) -> bool {
        self.foreign_reconciliation_defer_until(owners, id)
            .is_some()
    }

    // formal: blocked — Consume the observation of the Agent through this coordinator. | tokio clock | The page logic applies lease_span_is_live to the retained span. | reconciliation_owner_observation_is_single_use_at_the_exact_cutoff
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

    // formal: core — Withdraw the confirmed view of the coordinator. | agent_ownership::maintenance_rules::withdrawn_view
    fn withdraw_membership(&self) {
        OwnershipCoordinator::withdraw_membership(self);
    }

    // formal: core — Read the fixed policy of the coordinator. | agent_ownership::coordinator_rules::failures_are_contained
    fn contains_failures(&self) -> bool {
        OwnershipCoordinator::contains_failures(self)
    }

    // formal: core — Confirm the drain in the store, then settle the admitted writes. | agent_ownership::coordinator_lifecycle::retain_custody_error
    async fn prepare_drain(&self, until: Instant) -> Result<(), OwnershipError> {
        OwnershipCoordinator::prepare_drain(self, until).await
    }

    // formal: no decision — Return the retained authorities of the coordinator.
    async fn owned(&self) -> Vec<Arc<Authority>> {
        OwnershipCoordinator::owned(self).await
    }

    // formal: no decision — Revoke the given authority under the given cause.
    fn revoke_authority(&self, authority: &Authority, reason: &'static str) {
        authority.revoke_for(reason);
    }

    // formal: blocked — Revoke every retained authority under the map lock. | BTreeMap | The lock covers the whole pass. | shutdown_fences_generic_authority_and_requires_local_join_before_receiver_release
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
    // formal: no decision — Borrow the four signals of the process.
    fn lifecycle_signals(&self) -> LifecycleSignals<'_> {
        LifecycleSignals {
            member_deadline: &self.member_deadline,
            draining: &self.draining,
            failed: &self.failed,
            lifecycle: &self.lifecycle,
        }
    }

    // formal: blocked — Stop admission through the signals of the process. | tokio watch | lifecycle_stop_admission decides under the member lock. | admission_closed_before_activation_never_registers
    pub fn stop_admission(&self) {
        self.lifecycle_signals().stop_admission(self);
    }

    // formal: core — Drain through the signals of the process. | agent_ownership::coordinator_lifecycle::lifecycle_drain_admission
    pub async fn begin_drain(&self) -> Vec<Arc<Authority>> {
        self.lifecycle_signals().begin_drain(self).await
    }

    // formal: no decision — Publish a failure through the signals of the process.
    pub async fn fail(&self) {
        self.lifecycle_signals().fail(self);
    }
}
