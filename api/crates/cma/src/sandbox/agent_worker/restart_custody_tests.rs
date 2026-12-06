use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, AgentPlacementTarget, HeartbeatError, LifecycleLeaseClaim,
    Member, Membership, OwnershipCoordinator, OwnershipError, OwnershipLease, OwnershipStore,
    OwnershipToken, ParentPlacement, DEFAULT_MAX_OWNED_AGENTS, PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::AgentId;
use layer3_adapter::AdapterError;

use super::super::attempt::map_execution_outcome;
use super::super::attempt_timing::AttemptTiming;
use super::super::restart_outcomes::finish_stop;
use super::super::restart_spans::RestartTrace;
use super::super::ScheduleOutcome;
use super::*;
use crate::sandbox::worker::fenced_timeout::Outcome;
use crate::store::agent_worker_transaction::startup_transaction::UNKNOWN_COMMIT;

struct RenewingOwnershipStore {
    inner: MemoryOwnershipStore,
    lose_custody: AtomicBool,
    renewal_calls: Mutex<usize>,
}

impl RenewingOwnershipStore {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: MemoryOwnershipStore::default(),
            lose_custody: AtomicBool::new(false),
            renewal_calls: Mutex::new(0),
        })
    }

    fn set_custody_lost(&self, lost: bool) {
        self.lose_custody.store(lost, Ordering::SeqCst);
    }

    fn renewal_calls(&self) -> usize {
        *self.renewal_calls.lock().unwrap()
    }
}

#[async_trait::async_trait]
impl OwnershipStore for RenewingOwnershipStore {
    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.inner.register(member).await
    }

    async fn heartbeat(&self, id: &str, draining: bool) -> Result<Membership, OwnershipError> {
        self.inner.heartbeat(id, draining).await
    }

    async fn heartbeat_until(
        &self,
        id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, HeartbeatError> {
        self.inner.heartbeat_until(id, until).await
    }

    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.inner.membership().await
    }

    async fn owner(&self, id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.inner.owner(id).await
    }

    async fn has_owner_history(&self, id: &AgentId) -> Result<bool, OwnershipError> {
        self.inner.has_owner_history(id).await
    }

    async fn acquire(
        &self,
        id: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.inner.acquire(id, instance).await
    }

    async fn placement_target(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        self.inner.placement_target(id).await
    }

    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.inner.acquire_target(target, instance).await
    }

    fn parent_placement(&self) -> Option<&dyn ParentPlacement> {
        self.inner.parent_placement()
    }

    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        self.inner.renew(token).await
    }

    async fn renew_lifecycle_leases(
        &self,
        member: &str,
        claims: &[LifecycleLeaseClaim],
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        *self.renewal_calls.lock().unwrap() += 1;
        if self.lose_custody.load(Ordering::SeqCst) {
            return Ok(Vec::new());
        }
        let now_ms = self.inner.membership().await?.now_ms;
        let lease_ms = ActiveOpLease::LEASE_DURATION.as_millis() as i64;
        let mut confirmed = Vec::new();
        for claim in claims {
            if claim.lease.owner_member != member || now_ms >= claim.lease.lease_until_ms {
                continue;
            }
            let mut next = claim.clone();
            match claim.lease.phase {
                OpExecPhase::Executing => {
                    if now_ms >= claim.lease.deadline_at_ms {
                        continue;
                    }
                    let proposed = now_ms
                        .saturating_add(lease_ms)
                        .min(claim.lease.deadline_at_ms);
                    next.lease.lease_until_ms = proposed.max(claim.lease.lease_until_ms);
                }
                OpExecPhase::FencingRollback => {
                    let cap = claim.lease.lease_until_ms.saturating_add(lease_ms - 1);
                    let proposed = now_ms.saturating_add(lease_ms).min(cap);
                    next.lease.lease_until_ms = proposed.max(claim.lease.lease_until_ms);
                }
            }
            confirmed.push(next);
        }
        Ok(confirmed)
    }

    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.release(token).await
    }

    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.check(token).await
    }
}

#[derive(Clone, Default)]
struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogCapture {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

impl LogCapture {
    fn start() -> (Self, tracing::subscriber::DefaultGuard) {
        let log = Self::default();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(log.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

async fn setup_member(
    store: Arc<RenewingOwnershipStore>,
    member_id: &str,
) -> (Arc<OwnershipCoordinator>, i64) {
    let coordinator = OwnershipCoordinator::register(
        store.clone(),
        Member {
            instance_id: member_id.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: format!("http://{member_id}:8080"),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
    )
    .await
    .unwrap();
    let now_ms = store.membership().await.unwrap().now_ms;
    (coordinator, now_ms)
}

fn restart_lease(member_id: &str, admitted_at_ms: i64) -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "op-restart-test".into(),
        MajorOpKind::RestartAgent,
        member_id.into(),
        admitted_at_ms,
    )
    .expect("valid restart lease")
}

#[tokio::test(start_paused = true)]
async fn restart_crossing_5s_lease_boundary_succeeds_with_confirmed_renewals() {
    let (logs, _guard) = LogCapture::start();
    let store = RenewingOwnershipStore::new();
    let (coordinator, t0) = setup_member(store.clone(), "m-restart-5s").await;
    let agent_id = AgentId("agt_restart_5s".into());
    let authority = coordinator.acquire(&agent_id).await.unwrap().unwrap();
    let lease = restart_lease("m-restart-5s", t0);
    let initial_expiry_ms = lease.lease_until_ms;
    let trace = RestartTrace::for_test(&agent_id, &lease, Some(authority.token.epoch));
    let custody =
        RestartCustody::register(&coordinator, Some(authority), &agent_id, lease, t0, true)
            .expect("register restart custody");

    let renewer_coord = coordinator.clone();
    let renewer = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(1_500)).await;
            let _ = renewer_coord.maintain().await;
            let _ = renewer_coord.renew_tracked_lifecycle_leases().await;
        }
    });

    let result = custody
        .run_guarded(Duration::from_secs(30), &trace, async {
            tokio::time::sleep(Duration::from_millis(7_500)).await;
            Ok::<_, ()>("reopened-after-7500ms")
        })
        .await;
    renewer.abort();

    assert_eq!(result, Ok(Ok("reopened-after-7500ms")));
    assert!(store.renewal_calls() >= 4);
    assert!(custody.latest_lease().lease_until_ms > initial_expiry_ms + 5_000);
    let captured = logs.text();
    assert!(captured.contains("phase=\"lease_renewed\""), "{captured}");
    assert!(captured.contains("old_confirmed_expiry_ms="), "{captured}");
    assert!(captured.contains("new_confirmed_expiry_ms="), "{captured}");
    assert!(captured.contains("remaining_deadline_ms="), "{captured}");
}

#[tokio::test(start_paused = true)]
async fn restart_cancels_immediately_on_custody_loss_and_authority_revocation() {
    // Case A: failed lifecycle renewal (custody lost at store) cancels effect before 5 s expiry.
    let store = RenewingOwnershipStore::new();
    let (coordinator, t0) = setup_member(store.clone(), "m-custody-loss").await;
    let agent_id = AgentId("agt_custody_loss".into());
    let authority = coordinator.acquire(&agent_id).await.unwrap().unwrap();
    let lease = restart_lease("m-custody-loss", t0);
    let trace = RestartTrace::for_test(&agent_id, &lease, Some(authority.token.epoch));
    let custody =
        RestartCustody::register(&coordinator, Some(authority), &agent_id, lease, t0, true)
            .expect("register custody");

    let effect_dropped = Arc::new(AtomicBool::new(false));
    let effect_completed = Arc::new(AtomicBool::new(false));
    let drop_flag = effect_dropped.clone();
    let complete_flag = effect_completed.clone();
    let trigger_store = store.clone();
    let trigger_coord = coordinator.clone();
    let trigger = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        trigger_store.set_custody_lost(true);
        trigger_coord
            .renew_tracked_lifecycle_leases()
            .await
            .unwrap();
    });

    let started = tokio::time::Instant::now();
    let outcome = custody
        .run_guarded(Duration::from_secs(30), &trace, async move {
            let _guard = DropFlag(drop_flag);
            tokio::time::sleep(Duration::from_secs(10)).await;
            complete_flag.store(true, Ordering::SeqCst);
            Ok::<_, ()>(())
        })
        .await;
    trigger.await.unwrap();

    assert!(
        matches!(
            outcome,
            Err(CustodyStop::CustodyLost {
                reason: "custody_lost",
                ..
            })
        ),
        "unexpected outcome: {outcome:?}"
    );
    assert_eq!(started.elapsed(), Duration::from_secs(2));
    assert!(effect_dropped.load(Ordering::SeqCst));
    assert!(!effect_completed.load(Ordering::SeqCst));

    // Case B: direct ownership authority revocation cancels immediately.
    let store_b = RenewingOwnershipStore::new();
    let (coord_b, t0_b) = setup_member(store_b.clone(), "m-auth-revoke").await;
    let agent_b = AgentId("agt_auth_revoke".into());
    let auth_b = coord_b.acquire(&agent_b).await.unwrap().unwrap();
    let lease_b = restart_lease("m-auth-revoke", t0_b);
    let trace_b = RestartTrace::for_test(&agent_b, &lease_b, Some(auth_b.token.epoch));
    let custody_b = RestartCustody::register(
        &coord_b,
        Some(auth_b.clone()),
        &agent_b,
        lease_b,
        t0_b,
        true,
    )
    .expect("register custody b");

    let completed_b = Arc::new(AtomicBool::new(false));
    let completed_b_flag = completed_b.clone();
    let revoker = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(900)).await;
        auth_b.revoke();
    });

    let started_b = tokio::time::Instant::now();
    let outcome_b = custody_b
        .run_guarded(Duration::from_secs(30), &trace_b, async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            completed_b_flag.store(true, Ordering::SeqCst);
            Ok::<_, ()>(())
        })
        .await;
    revoker.await.unwrap();

    assert!(
        matches!(
            outcome_b,
            Err(CustodyStop::CustodyLost {
                reason: "authority_revoked",
                ..
            })
        ),
        "unexpected outcome_b: {outcome_b:?}"
    );
    assert_eq!(started_b.elapsed(), Duration::from_millis(900));
    assert!(!completed_b.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn restart_respects_original_45s_deadline_even_with_renewals_and_overshoot() {
    // Sub-case A: continuous confirmed renewals still halt at exact 45 s operation deadline.
    let store = RenewingOwnershipStore::new();
    let (coordinator, t0) = setup_member(store.clone(), "m-deadline-45s").await;
    let agent_id = AgentId("agt_deadline_45s".into());
    let authority = coordinator.acquire(&agent_id).await.unwrap().unwrap();
    let lease = restart_lease("m-deadline-45s", t0);
    assert_eq!(lease.deadline_at_ms - t0, 45_000);
    let trace = RestartTrace::for_test(&agent_id, &lease, Some(authority.token.epoch));
    let custody =
        RestartCustody::register(&coordinator, Some(authority), &agent_id, lease, t0, true)
            .expect("register deadline custody");

    let renewer_coord = coordinator.clone();
    let renewer = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(1_500)).await;
            let _ = renewer_coord.maintain().await;
            let _ = renewer_coord.renew_tracked_lifecycle_leases().await;
        }
    });

    let completed = Arc::new(AtomicBool::new(false));
    let completed_flag = completed.clone();
    let started = tokio::time::Instant::now();
    let outcome = custody
        .run_guarded(Duration::from_secs(90), &trace, async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            completed_flag.store(true, Ordering::SeqCst);
            Ok::<_, ()>(())
        })
        .await;
    renewer.abort();

    assert!(
        matches!(outcome, Err(CustodyStop::DeadlineExceeded { .. })),
        "expected DeadlineExceeded, got {outcome:?}"
    );
    assert_eq!(started.elapsed(), Duration::from_secs(45));
    assert!(!completed.load(Ordering::SeqCst));

    // Sub-case B: even if a lease's lease_until_ms overshoots deadline_at_ms, execution still halts at deadline_at_ms.
    let store_b = RenewingOwnershipStore::new();
    let (coord_b, t0_b) = setup_member(store_b.clone(), "m-overshoot").await;
    let agent_b = AgentId("agt_overshoot".into());
    let mut lease_b = restart_lease("m-overshoot", t0_b);
    lease_b.lease_until_ms = lease_b.deadline_at_ms + 15_000;
    let trace_b = RestartTrace::for_test(&agent_b, &lease_b, Some(1));
    let custody_b = RestartCustody::register(&coord_b, None, &agent_b, lease_b, t0_b, true)
        .expect("register overshoot custody");
    let started_b = tokio::time::Instant::now();
    let outcome_b = custody_b
        .run_guarded(Duration::from_secs(90), &trace_b, async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            Ok::<_, ()>(())
        })
        .await;
    assert!(matches!(
        outcome_b,
        Err(CustodyStop::DeadlineExceeded { .. })
    ));
    assert_eq!(started_b.elapsed(), Duration::from_secs(45));

    // Sub-case C: FencingRollback (enforce_execution_deadline = false) can renew past deadline_at_ms.
    let store_c = RenewingOwnershipStore::new();
    let (coord_c, t0_c) = setup_member(store_c.clone(), "m-rollback").await;
    let agent_c = AgentId("agt_rollback".into());
    let mut lease_c = restart_lease("m-rollback", t0_c);
    lease_c.phase = OpExecPhase::FencingRollback;
    lease_c.deadline_at_ms = t0_c;
    let trace_c = RestartTrace::for_test(&agent_c, &lease_c, Some(1));
    let custody_c = RestartCustody::register(&coord_c, None, &agent_c, lease_c, t0_c, false)
        .expect("register rollback custody");
    let renewer_c = {
        let coord = coord_c.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(1_500)).await;
                let _ = coord.maintain().await;
                let _ = coord.renew_tracked_lifecycle_leases().await;
            }
        })
    };
    let outcome_c = custody_c
        .run_guarded(Duration::from_secs(30), &trace_c, async {
            tokio::time::sleep(Duration::from_secs(7)).await;
            Ok::<_, ()>("quiesced")
        })
        .await;
    renewer_c.abort();
    assert_eq!(outcome_c, Ok(Ok("quiesced")));
}

#[tokio::test(start_paused = true)]
async fn restart_explicit_retry_and_error_classification_preserve_exact_reasons() {
    let (logs, _guard) = LogCapture::start();

    assert_eq!(
        classify_adapter_error(&AdapterError::Unavailable("reset".into()), 20_000),
        RestartDisposition::Retry {
            reason: "transport_unavailable",
            delay: Duration::from_millis(DEFAULT_TRANSIENT_RETRY_MS),
        }
    );
    assert_eq!(
        classify_adapter_error(&AdapterError::AtCapacity("full".into()), 20_000),
        RestartDisposition::Retry {
            reason: "runtime_capacity",
            delay: Duration::from_millis(HOLD_RETRY_MS),
        }
    );
    assert_eq!(
        classify_adapter_error(&AdapterError::RuntimeLedgerHold("held".into()), 20_000),
        RestartDisposition::Retry {
            reason: "runtime_ledger_hold",
            delay: Duration::from_millis(HOLD_RETRY_MS),
        }
    );
    assert_eq!(
        classify_adapter_error(
            &AdapterError::OperationIdentityConflict("mismatch".into()),
            20_000,
        ),
        RestartDisposition::IdentityRefused {
            reason: "identity_refused",
        }
    );
    assert_eq!(
        classify_adapter_error(&AdapterError::Rejected("refused".into()), 20_000),
        RestartDisposition::IdentityRefused {
            reason: "identity_refused",
        }
    );
    assert_eq!(
        classify_adapter_error(&AdapterError::Unsupported("missing".into()), 20_000),
        RestartDisposition::IdentityRefused {
            reason: "runtime_unsupported",
        }
    );
    assert_eq!(
        classify_adapter_error(&AdapterError::StaleFence { current_fence: 9 }, 20_000),
        RestartDisposition::StaleFence {
            reason: "stale_fence",
        }
    );
    assert_eq!(
        classify_adapter_error(&AdapterError::AccessRevoked, 20_000),
        RestartDisposition::Superseded {
            reason: "access_revoked",
        }
    );

    assert!(is_unknown_commit(&SandboxStoreError::Unavailable(
        UNKNOWN_COMMIT.into()
    )));
    assert_eq!(
        classify_store_error(&SandboxStoreError::Unavailable(
            "Restart Ready publication is unconfirmed".into()
        )),
        ("unknown_commit", "unknown_commit")
    );
    assert_eq!(
        classify_store_error(&SandboxStoreError::Unavailable("transient io".into())),
        ("store_error", "store_unavailable")
    );

    assert_eq!(
        bounded_retry_delay(10, 10_000),
        Duration::from_millis(MIN_RETRY_WAKE_MS)
    );
    assert_eq!(
        bounded_retry_delay(30_000, 10_000),
        Duration::from_millis(MAX_RETRY_WAKE_MS)
    );
    assert_eq!(bounded_retry_delay(500, 120), Duration::from_millis(120));

    let agent_id = AgentId("agt_explicit_retry".into());
    let lease = restart_lease("m-retry", 1_000);
    let trace = RestartTrace::for_test(&agent_id, &lease, Some(3));
    let expired = finish_stop(
        CustodyStop::LeaseExpired {
            old_expiry_ms: 6_000,
            now_ms: 6_000,
        },
        &trace,
        6_000,
        46_000,
    );
    assert_eq!(
        expired,
        Outcome::Retry {
            reason: "lease_expired",
            delay: Duration::from_millis(DEFAULT_TRANSIENT_RETRY_MS),
        }
    );

    // Explicit Retry maps to ScheduleOutcome::Retry (NEVER ScheduleOutcome::Completed).
    let mut timing = AttemptTiming::new();
    let scheduled = map_execution_outcome(expired, &mut timing);
    assert_eq!(
        scheduled,
        ScheduleOutcome::Retry {
            reason: "lease_expired",
            delay: Duration::from_millis(DEFAULT_TRANSIENT_RETRY_MS),
        }
    );
    assert_ne!(scheduled, ScheduleOutcome::Completed);
    assert_eq!(timing.retry_reason, Some("lease_expired"));
    assert_eq!(timing.next_wake_ms, Some(DEFAULT_TRANSIENT_RETRY_MS));

    let captured = logs.text();
    assert!(captured.contains("phase=\"attempt_end\""), "{captured}");
    assert!(captured.contains("outcome=\"retry\""), "{captured}");
    assert!(captured.contains("reason=\"lease_expired\""), "{captured}");
    assert!(captured.contains("cancelled=true"), "{captured}");
    assert!(captured.contains("next_wake_ms=250"), "{captured}");
}
