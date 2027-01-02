use std::future::Future;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

use crate::agent_ownership::validity::{validity_is_receiver_cancelled, validity_is_unpublished};
use crate::agent_ownership::{
    cleanup_pacing::CleanupAuthority, heartbeat_retry::TransientEpisode, receiver_binding, Validity,
};
use crate::ownership::{
    complete_local_work, lease_span_is_live, local_renewal, local_work_admission,
    local_work_release, prompt_admitted, retry_evidence_action, AuthoritySignal,
    AuthoritySignalAction, LocalRenewal, LocalWorkAdmission, RetryEvidenceAction, SampledDeadline,
};
use crate::receiver_maintenance::cooperative_handoff_blocked;
use tokio::sync::watch;
use tokio::time::Instant;

use super::{transport::RegisteredReceiver, OwnershipError, OwnershipStore, OwnershipToken};
mod renewal;
mod retirement;
pub(super) use retirement::CleanupState;

tokio::task_local! {
    static EXECUTION_AUTHORITY: Arc<Authority>;
}

/// The token captured at the start of this execution, never a lookup of whatever
/// epoch happens to be current when a late provider result finally returns.
// formal: no decision — Clone the token of the authority that this execution captured, when it has one.
pub fn execution_owner() -> Option<OwnershipToken> {
    execution_authority().map(|authority| authority.token.clone())
}

// formal: no decision — Read the authority from the Tokio task scope, when there is one.
pub fn execution_authority() -> Option<Arc<Authority>> {
    EXECUTION_AUTHORITY.try_with(Arc::clone).ok()
}

#[cfg(test)]
#[path = "authority_retry_evidence_tests.rs"]
mod retry_evidence_tests;

pub(super) use crate::agent_ownership::maintenance_rules::ReceiverCancellation;

/// Monotonic local cancellation complements the durable and receiving-runtime
/// fences. A revoked/expired authority can never be revived by a late renewal.
pub struct Authority {
    pub(super) retry_evidence:
        std::sync::OnceLock<Arc<layer3_adapter::owner_protocol::OwnershipEvidence>>,
    pub token: OwnershipToken,
    pub(super) placement_target: std::sync::OnceLock<super::AgentPlacementTarget>,
    pub(super) policy: super::MaintenancePolicy,
    // Diagnostic lineage only. Ownership fences use the token and receiver settlement.
    pub(super) sandbox_sha256: std::sync::OnceLock<String>,
    pub(super) retiring: AtomicBool,
    pub(super) receiver_failure:
        std::sync::OnceLock<layer3_adapter::owner_protocol::OwnershipFailure>,
    pub(super) receiver_failure_recording: std::sync::OnceLock<watch::Receiver<bool>>,
    pub(super) cleanup: tokio::sync::Mutex<CleanupState>,
    pub(super) renewal: std::sync::Mutex<Option<Arc<super::lease_operation::LeaseWrite>>>,
    validity: watch::Sender<Validity>,
    member_deadline: Option<Arc<std::sync::Mutex<Instant>>>,
    active_work: watch::Sender<usize>,
    pub(super) store: Option<Arc<dyn OwnershipStore>>,
    pub(super) receivers: std::sync::Mutex<std::collections::BTreeMap<String, RegisteredReceiver>>,
    pub(super) confirmed_receivers: std::sync::Mutex<std::collections::BTreeSet<String>>,
    #[cfg(feature = "qualification-hooks")]
    pub(super) qualification_revoke:
        std::sync::Mutex<Option<super::transport::QualificationRevoke>>,
}

impl CleanupAuthority for Authority {
    // formal: no decision — Borrow the retained ownership token.
    fn token(&self) -> &super::OwnershipToken {
        &self.token
    }

    // formal: core — Give the pacing the binding of the receivers that this owner has registered and confirmed. | agent_ownership::receiver_binding::receiver_name_coverage
    fn receiver_binding(&self) -> Option<([u8; 32], bool)> {
        Authority::receiver_binding(self)
    }

    // formal: core — Record one warning for the operator and name the receiver only if it is the only one. | tracing | The record carries digests, the epoch, the failures and the delay, never raw identities. | agent_ownership::local_custody_rules::sole_receiver
    fn report_unconfirmed_cleanup(&self, failures: u32, delay: Duration) {
        let fields = self.receiver_correlation();
        super::receiver_diagnostics::with_root(|| {
            tracing::warn!(target: super::receiver_diagnostics::TARGET, parent: None,
                agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
                instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
                epoch = self.token.epoch, stage = "cleanup_pacing", reason = "unconfirmed",
                failures, retry_after_ms = delay.as_millis() as u64,
                intervention_required = true, "Ownership receiver cleanup still requires confirmation");
        });
    }
}

impl Authority {
    // formal: core — Bind the registered receivers of this owner and say whether each of them is confirmed. | agent_ownership::receiver_binding::receiver_name_coverage
    pub(super) fn receiver_binding(&self) -> Option<([u8; 32], bool)> {
        receiver_binding::receiver_binding(&self.receivers, &self.confirmed_receivers)
    }

    // formal: blocked — Record a confirmation only for a registered receiver while this owner is current. | FnOnce | The shared confirmation takes the live check as a generic closure and runs it under the registry lock. It decides by receiver_handshake_action. | arbitrary_or_cancelled_confirmation_never_verifies_a_receiver
    pub(super) fn confirm_receiver_binding(&self, identity: &str) {
        receiver_binding::confirm_receiver_binding(
            &self.receivers,
            &self.confirmed_receivers,
            identity,
            || self.is_current(),
        );
    }

    // formal: no decision — Construct a live owner with the given deadline and without receivers, work or a store.
    pub fn new(token: OwnershipToken, deadline: Instant) -> Arc<Self> {
        let validity = watch::channel(Validity::Live {
            until: deadline,
            heartbeat_mark: None,
        })
        .0;
        Arc::new(Self {
            retry_evidence: Default::default(),
            token,
            placement_target: Default::default(),
            policy: super::MaintenancePolicy::Legacy,
            sandbox_sha256: Default::default(),
            retiring: AtomicBool::new(false),
            receiver_failure: Default::default(),
            receiver_failure_recording: Default::default(),
            cleanup: tokio::sync::Mutex::new(CleanupState::default()),
            renewal: std::sync::Mutex::new(None),
            validity,
            member_deadline: None,
            active_work: watch::channel(0).0,
            store: None,
            receivers: Default::default(),
            confirmed_receivers: Default::default(),
            #[cfg(feature = "qualification-hooks")]
            qualification_revoke: Default::default(),
        })
    }

    #[cfg(test)]
    pub(super) fn with_store(
        token: OwnershipToken,
        deadline: Instant,
        store: Arc<dyn OwnershipStore>,
    ) -> Arc<Self> {
        Self::with_store_policy(
            token,
            deadline,
            store,
            super::MaintenancePolicy::Legacy,
            None,
        )
    }

    // formal: no decision — Construct a live owner and set its store, its policy and the deadline of its member.
    pub(super) fn with_store_policy(
        token: OwnershipToken,
        deadline: Instant,
        store: Arc<dyn OwnershipStore>,
        policy: super::MaintenancePolicy,
        member_deadline: Option<Arc<std::sync::Mutex<Instant>>>,
    ) -> Arc<Self> {
        let mut authority = Self::new(token, deadline);
        let inner = Arc::get_mut(&mut authority).unwrap();
        inner.policy = policy;
        inner.store = Some(store);
        inner.member_deadline = member_deadline;
        authority
    }

    // formal: no decision — Construct an owner that was never published. It is retiring and its local work has ended.
    pub(super) fn unpublished(
        token: OwnershipToken,
        store: Arc<dyn OwnershipStore>,
        policy: super::MaintenancePolicy,
    ) -> Arc<Self> {
        let mut authority = Self::with_store_policy(token, Instant::now(), store, policy, None);
        let inner = Arc::get_mut(&mut authority).unwrap();
        inner.validity.send_replace(Validity::Unpublished);
        inner.cleanup.get_mut().local_quiescent = true;
        inner
            .retiring
            .store(true, std::sync::atomic::Ordering::Release);
        authority
    }

    // formal: no decision — Read the placement that was captured with the grant, when there is one.
    pub fn placement_target(&self) -> Option<&super::AgentPlacementTarget> {
        self.placement_target.get()
    }

    // formal: core — Observe the validity under the watch and evaluate its exact unpublished tag. | agent_ownership::validity::validity_is_unpublished
    pub fn is_unpublished(&self) -> bool {
        validity_is_unpublished(self.observe_validity())
    }

    // formal: core — The watched validity supplies its exact live deadline. | agent_ownership::validity::validity_deadline
    pub fn is_current(&self) -> bool {
        self.observe_validity().deadline().is_some()
    }

    // formal: core — Check the actual local work count without considering a remote turn observation. | receiver_maintenance::cooperative_handoff_blocked
    pub fn has_active_work(&self) -> bool {
        cooperative_handoff_blocked(self.active_work_count(), None)
    }

    // formal: blocked — Read the exact count from the Tokio watch. | agent_ownership::coordination::authority::tests::revocation_refuses_new_work_and_join_waits_for_every_guard
    pub fn active_work_count(&self) -> usize {
        *self.active_work.borrow()
    }

    // formal: blocked — Tokio calls back under the lock of the watch. The callback takes one clock sample and applies observe_changed. | agent_ownership::coordination::authority::tests::observe_validity_notifies_once_at_the_exact_deadline
    fn observe_validity(&self) -> Validity {
        let mut observed = Validity::Unpublished;
        self.validity.send_if_modified(|state| {
            let changed = state.observe_changed(Instant::now());
            observed = *state;
            changed
        });
        observed
    }

    // formal: blocked — Update the exact authority watch using the Tokio sample under its lock and apply with_heartbeat_mark through mark_heartbeat. | retry_retirement_requires_the_expired_owners_own_heartbeat
    pub(in crate::agent_ownership::coordination) fn mark_heartbeat(&self, episode: u64) {
        self.validity
            .send_modify(|state| state.mark_heartbeat(Instant::now(), episode));
    }

    // formal: blocked — Apply select_retry_expiry_mark through retire_retry_expiry under the watch lock before publishing retirement. | retry_retirement_requires_the_expired_owners_own_heartbeat
    pub(in crate::agent_ownership::coordination) fn retire_retry_expiry(
        &self,
        episode: TransientEpisode,
    ) -> bool {
        let mut retired = false;
        self.validity
            .send_modify(|state| retired = state.retire_retry_expiry(Instant::now(), episode));
        if retired {
            self.retiring.store(true, Ordering::Release);
            tracing::info!(target: "layer2_core::agent_ownership::authority", parent: None, stage = "owner_renewal", outcome = "trusted_retry_expiry",
                epoch = self.token.epoch, "Expired owner retained for recovery after membership retry");
        }
        retired
    }

    /// The current local custody cutoff for bounding an already-admitted effect.
    // formal: core — Observe the watch under its lock before selecting the exact live deadline. | agent_ownership::validity::validity_deadline
    pub fn established_deadline(&self) -> Option<Instant> {
        self.observe_validity().deadline()
    }

    /// Keep one heartbeat interval for publishing and delivering a new prompt.
    /// This never extends ownership or shortens a receiver's existing lease.
    // formal: blocked — Sample the live owner and optional member deadline before comparing both to one Tokio time. | new_prompts_need_both_leases_without_revoking_existing_work
    pub fn can_start_prompt(&self) -> bool {
        let Some(owner) = self.established_deadline() else {
            return false;
        };
        let member = self
            .member_deadline
            .as_ref()
            .map(|member| *member.lock().unwrap());
        let now = Instant::now();
        prompt_admitted(
            super::remaining_ns(owner, now),
            member.map(|until| super::remaining_ns(until, now)),
            super::HEARTBEAT_INTERVAL_MS * 1_000_000,
        )
    }

    // formal: blocked — The Tokio clock and watch sender sample and apply the local renewal. | local_renewal_cannot_revive_expired_or_revoked_authority
    pub fn renew_until(&self, next: Instant) -> Result<(), OwnershipError> {
        let mut renewed = false;
        self.validity.send_modify(|state| {
            let now = Instant::now();
            state.observe(now);
            let proposed = SampledDeadline {
                deadline: next,
                remaining_ns: super::remaining_ns(next, now),
            };
            match local_renewal(state.deadline().is_some(), proposed) {
                LocalRenewal::SetDeadline(until) => {
                    *state = Validity::Live {
                        until,
                        heartbeat_mark: None,
                    };
                    renewed = true;
                }
                LocalRenewal::Revoke => state.revoke(now, "renewal_deadline"),
                LocalRenewal::Preserve => (),
            }
        });
        if renewed {
            Ok(())
        } else {
            Err(OwnershipError::Stale)
        }
    }

    /// Receiver failure cancels one Agent, independently of process membership.
    // formal: core — Apply the exact receiver-cancelled predicate to the retained validity sample. | agent_ownership::validity::validity_is_receiver_cancelled
    pub fn receiver_cancelled(&self) -> bool {
        validity_is_receiver_cancelled(*self.validity.borrow())
    }

    // formal: no decision — Read the first recorded failure of a receiver, when there is one.
    pub fn receiver_failure(&self) -> Option<layer3_adapter::owner_protocol::OwnershipFailure> {
        self.receiver_failure.get().copied()
    }

    /// A reused authority may already have sent confirmations. Never invent an
    /// initial-handshake history by installing the observer after that point.
    // formal: core — Read the retained evidence and count under the registry lock and apply the exact evidence plan. | ownership::retry_evidence_action
    pub fn observe_retry_evidence(
        &self,
    ) -> Option<Arc<layer3_adapter::owner_protocol::OwnershipEvidence>> {
        let receivers = self.receivers.lock().unwrap();
        match retry_evidence_action(self.retry_evidence.get(), receivers.len()) {
            RetryEvidenceAction::Reuse(evidence) => Some(evidence.clone()),
            RetryEvidenceAction::Install => {
                Some(self.retry_evidence.get_or_init(Default::default).clone())
            }
            RetryEvidenceAction::Refuse => None,
        }
    }

    // formal: blocked — Sample the Tokio deadline while updating the watch with the selected cancellation. | authority_expiry_at_the_cutoff_precedes_revocation_and_retirement
    pub(super) fn cancel_receiver_from(&self, source: &'static str) -> ReceiverCancellation {
        // Publish the cause before revoking so concurrent maintenance can
        // distinguish receiver cancellation from genuine ownership loss.
        let mut outcome = ReceiverCancellation::NotLive;
        self.validity.send_modify(|state| {
            // A receiver callback arriving after generic revocation/expiry
            // must not relabel genuine ownership loss as receiver cancellation.
            outcome = match state.signal(Instant::now(), AuthoritySignal::CancelReceiver(source)) {
                AuthoritySignalAction::CancelReceiver { .. } => {
                    ReceiverCancellation::CancelledWhileLive
                }
                AuthoritySignalAction::AlreadyCancelled => {
                    ReceiverCancellation::AlreadySafelyCancelled
                }
                _ => ReceiverCancellation::NotLive,
            };
        });
        outcome
    }

    // formal: core — Wait until the live deadline or the next watch notification. Apply the strict-positive span at each clock sample. | ownership::lease_span_is_live
    pub async fn revoked(&self) {
        let mut validity = self.validity.subscribe();
        loop {
            let observed = *validity.borrow_and_update();
            let Some(until) = observed.deadline() else {
                return;
            };
            if !lease_span_is_live(super::remaining_ns(until, Instant::now())) {
                if self.observe_validity().deadline().is_none() {
                    return;
                }
                continue;
            }
            tokio::select! {
                changed = validity.changed() => if changed.is_err() { return },
                _ = tokio::time::sleep_until(until) => (),
            }
        }
    }

    /// Spawned tasks must explicitly capture this authority and enter their own
    /// scope; Tokio task locals intentionally do not transfer implicitly.
    // formal: core — Biased revocation keeps precedence. Apply the actual local deadline to a completed provider result. | ownership::complete_local_work
    pub async fn run<F: Future>(
        self: &Arc<Self>,
        operation: F,
    ) -> Result<F::Output, OwnershipError> {
        let _work = self.admit_work()?;
        let bound = self.clone();
        tokio::select! {
            biased;
            _ = self.revoked() => Err(OwnershipError::Stale),
            result = EXECUTION_AUTHORITY.scope(self.clone(), layer3_adapter::owner_protocol::scope(bound, operation)) => {
                complete_local_work(self.established_deadline(), result)
            }
        }
    }

    // formal: blocked — The compiler inventory cannot follow the Tokio watch callback that applies ownership::local_work_admission to the sampled authority and locked count. | agent_ownership::coordination::authority::tests::revocation_refuses_new_work_and_join_waits_for_every_guard
    pub(super) fn admit_work(&self) -> Result<ActiveWork<'_>, OwnershipError> {
        let admitted = self.active_work.send_if_modified(|count| {
            match local_work_admission(self.is_current(), *count) {
                LocalWorkAdmission::Refuse => false,
                LocalWorkAdmission::Admit(next) => {
                    *count = next;
                    true
                }
                LocalWorkAdmission::Overflow => {
                    // Preserve the native arithmetic overflow behavior for this build.
                    *count += 1;
                    true
                }
            }
        });
        admitted
            .then(|| ActiveWork(&self.active_work))
            .ok_or(OwnershipError::Stale)
    }

    // formal: blocked — The compiler inventory cannot follow the Tokio wait predicate that applies receiver_maintenance::cooperative_handoff_blocked to the locked count. | agent_ownership::coordination::authority::tests::revocation_refuses_new_work_and_join_waits_for_every_guard
    pub(super) async fn join_local_work(&self) -> Result<(), OwnershipError> {
        // Revocation closes admission before examining this count. Use the
        // admission lock to include any racing work that passed is_current.
        self.active_work
            .subscribe()
            .wait_for(|count| !cooperative_handoff_blocked(*count, None))
            .await
            .map(|_| ())
            .map_err(|_| OwnershipError::Unavailable("local ownership join ended".into()))
    }
}

pub(super) struct ActiveWork<'a>(&'a watch::Sender<usize>);

impl Drop for ActiveWork<'_> {
    // formal: blocked — The compiler inventory cannot follow the Tokio watch callback that applies ownership::local_work_release to the locked count. | agent_ownership::coordination::authority::tests::revocation_refuses_new_work_and_join_waits_for_every_guard
    fn drop(&mut self) {
        self.0
            .send_modify(|count| match local_work_release(*count) {
                Some(next) => *count = next,
                // Preserve the native arithmetic overflow behavior for this build.
                None => *count -= 1,
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_types::AgentId;
    use std::time::Duration;

    fn authority() -> Arc<Authority> {
        Authority::new(
            OwnershipToken {
                agent_id: AgentId("agent".into()),
                instance_id: "owner".into(),
                epoch: 1,
                protocol: super::super::PROTOCOL_VERSION,
            },
            Instant::now() + Duration::from_secs(30),
        )
    }

    #[tokio::test(start_paused = true)]
    async fn new_prompts_need_both_leases_without_revoking_existing_work() {
        let mut owner = authority();
        let now = Instant::now();
        let window = Duration::from_millis(super::super::HEARTBEAT_INTERVAL_MS);
        let member = Arc::new(std::sync::Mutex::new(now + window));
        Arc::get_mut(&mut owner).unwrap().member_deadline = Some(member.clone());
        assert!(!owner.can_start_prompt());
        assert!(owner.is_current());

        *member.lock().unwrap() = now + window + Duration::from_nanos(1);
        assert!(owner.can_start_prompt());
        *member.lock().unwrap() = now + Duration::from_secs(60);
        assert!(owner.can_start_prompt());
        tokio::time::advance(Duration::from_secs(30) - window).await;
        assert!(!owner.can_start_prompt());
        assert!(owner.is_current());
        owner.renew_until(now + Duration::from_secs(60)).unwrap();
        assert!(owner.can_start_prompt());
        owner.revoke();
        assert!(!owner.can_start_prompt());
    }

    #[tokio::test(start_paused = true)]
    async fn expiry_observers_and_late_renewal_preserve_the_original_deadline() {
        for observer in 0..3 {
            let authority = authority();
            let until = authority.observe_validity().deadline().unwrap();
            tokio::time::advance(Duration::from_secs(30)).await;
            match observer {
                0 => assert!(!authority.is_current()),
                1 => authority.revoked().await,
                _ => assert_eq!(
                    authority.renew_until(Instant::now() + Duration::from_secs(30)),
                    Err(OwnershipError::Stale)
                ),
            }
            assert_eq!(
                *authority.validity.borrow(),
                Validity::Expired {
                    previous_until: until,
                    mark: None
                }
            );
            authority.revoke();
            assert_eq!(authority.cancel_receiver(), ReceiverCancellation::NotLive);
            assert_eq!(
                *authority.validity.borrow(),
                Validity::Expired {
                    previous_until: until,
                    mark: None
                }
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn generic_revocation_never_acquires_expiry_or_receiver_cancellation_cause() {
        let authority = authority();
        authority.revoke();
        tokio::time::advance(Duration::from_secs(31)).await;
        authority.revoked().await;
        assert_eq!(authority.cancel_receiver(), ReceiverCancellation::NotLive);
        assert_eq!(
            authority.renew_until(Instant::now() + Duration::from_secs(30)),
            Err(OwnershipError::Stale)
        );
        assert_eq!(
            *authority.validity.borrow(),
            Validity::Revoked("explicit_revocation")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn repeated_revocation_preserves_live_receiver_cancellation() {
        let authority = authority();
        let previous_until = authority.observe_validity().deadline().unwrap();
        assert_eq!(
            authority.cancel_receiver(),
            ReceiverCancellation::CancelledWhileLive
        );
        authority.revoke();
        tokio::time::advance(Duration::from_secs(31)).await;
        authority.revoke();
        assert_eq!(
            authority.cancel_receiver(),
            ReceiverCancellation::AlreadySafelyCancelled
        );
        assert!(authority.receiver_cancelled());
        assert!(!authority.is_current());
        assert_eq!(
            *authority.validity.borrow(),
            Validity::ReceiverCancelled {
                previous_until,
                source: "receiver_cancelled"
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn expiry_cancels_pending_provider_result_and_late_renewal_cannot_revive_it() {
        let authority = authority();
        let (result, receive) = tokio::sync::oneshot::channel::<()>();
        let pending = tokio::spawn({
            let authority = authority.clone();
            async move { authority.run(receive).await }
        });
        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(matches!(pending.await.unwrap(), Err(OwnershipError::Stale)));
        assert!(result.send(()).is_err());
        assert_eq!(
            authority.renew_until(Instant::now() + Duration::from_secs(30)),
            Err(OwnershipError::Stale)
        );
        assert!(!authority.is_current());
    }

    #[tokio::test(start_paused = true)]
    async fn completed_work_refuses_authority_revoked_during_effect() {
        let authority = authority();
        let completed = authority.run(async { 41u64 }).await;
        assert_eq!(completed, Ok(41));
        let stale = authority
            .run(async {
                authority.revoke();
                83u64
            })
            .await;
        assert_eq!(stale, Err(OwnershipError::Stale));
        assert!(execution_authority().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn revocation_refuses_new_work_and_join_waits_for_every_guard() {
        let authority = authority();
        assert_eq!(authority.active_work_count(), 0);
        let first = authority.admit_work().unwrap();
        assert_eq!(authority.active_work_count(), 1);
        let last = authority.admit_work().unwrap();
        assert_eq!(authority.active_work_count(), 2);
        let mut updates = authority.active_work.subscribe();
        assert_eq!(*updates.borrow_and_update(), 2);

        authority.revoke();
        assert!(matches!(authority.admit_work(), Err(OwnershipError::Stale)));
        assert!(!updates.has_changed().unwrap());

        let mut join = std::pin::pin!(authority.join_local_work());
        tokio::select! {
            biased;
            _ = &mut join => panic!("join completed with two work guards"),
            _ = std::future::ready(()) => {}
        }
        drop(first);
        assert_eq!(authority.active_work_count(), 1);
        assert_eq!(*updates.borrow_and_update(), 1);
        tokio::select! {
            biased;
            _ = &mut join => panic!("join completed with a retained work guard"),
            _ = std::future::ready(()) => {}
        }
        drop(last);
        assert_eq!(authority.active_work_count(), 0);
        assert_eq!(*updates.borrow_and_update(), 0);
        assert_eq!(join.await, Ok(()));
    }

    #[tokio::test(start_paused = true)]
    async fn observe_validity_notifies_once_at_the_exact_deadline() {
        let authority = authority();
        let mut observer = authority.validity.subscribe();
        assert!(authority.is_current());
        assert!(!observer.has_changed().unwrap());

        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(!authority.is_current());
        assert!(observer.has_changed().unwrap());
        let _observed = *observer.borrow_and_update();
        assert!(!authority.is_current());
        assert!(!observer.has_changed().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn scoped_token_is_exact_and_revocation_cancels_all_waiters() {
        let authority = authority();
        assert!(execution_owner().is_none());
        let token = authority
            .run(async { execution_owner().unwrap() })
            .await
            .unwrap();
        assert_eq!(token, authority.token);
        assert!(execution_owner().is_none());
        let mut waiters = tokio::task::JoinSet::new();
        for _ in 0..3 {
            let authority = authority.clone();
            waiters.spawn(async move { authority.run(std::future::pending::<()>()).await });
        }
        authority.revoke();
        while let Some(result) = waiters.join_next().await {
            assert_eq!(result.unwrap(), Err(OwnershipError::Stale));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn successful_renewal_keeps_waiters_until_new_deadline() {
        let authority = authority();
        let pending = tokio::spawn({
            let authority = authority.clone();
            async move {
                authority.revoked().await;
            }
        });
        tokio::time::advance(Duration::from_secs(20)).await;
        authority
            .renew_until(Instant::now() + Duration::from_secs(30))
            .unwrap();
        tokio::time::advance(Duration::from_secs(10)).await;
        assert!(authority.is_current());
        assert!(!pending.is_finished());
        tokio::time::advance(Duration::from_secs(20)).await;
        pending.await.unwrap();
        assert!(!authority.is_current());
    }
}
