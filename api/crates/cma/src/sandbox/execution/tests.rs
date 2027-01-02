use super::*;
use crate::sandbox::worker::fenced_timeout::{
    OperationResource, QuiescenceAuthority, QuiescenceEvidence, QuiescenceTarget,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::SandboxId;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default)]
struct Execution {
    steps: Mutex<Vec<&'static str>>,
    error: Option<PhaseBError>,
    revive_delay: Option<Duration>,
    image_hook: Option<Box<dyn Fn() + Send + Sync>>,
    pending: bool,
    lost: Option<Confirmed<RollbackCause>>,
    retry_result: Option<Confirmed<()>>,
    expected_retry_at_ms: Option<i64>,
    armed_retry_wakes: Mutex<Vec<(tokio::time::Instant, i64)>>,
}

impl Execution {
    fn record(&self, step: &'static str) {
        self.steps.lock().unwrap().push(step);
    }

    fn phase_b(&self, step: &'static str) -> Result<(), PhaseBError> {
        self.record(step);
        match &self.error {
            None => Ok(()),
            Some(PhaseBError::RetryAfter(delay)) => Err(PhaseBError::RetryAfter(*delay)),
            Some(PhaseBError::RetryNativeHomeAt { ready_at, class }) => {
                Err(PhaseBError::RetryNativeHomeAt {
                    ready_at: *ready_at,
                    class: *class,
                })
            }
            Some(PhaseBError::Fatal) => Err(PhaseBError::Fatal),
            Some(PhaseBError::CreateCredentialExpiry) => Err(PhaseBError::CreateCredentialExpiry),
            Some(PhaseBError::RetainedRuntimeUnverified) => {
                Err(PhaseBError::RetainedRuntimeUnverified)
            }
            Some(PhaseBError::CustodyLost) => Err(PhaseBError::CustodyLost),
        }
    }
}

#[async_trait::async_trait]
impl TimeoutPersistence for Execution {
    type Error = SandboxStoreError;

    async fn refresh_incarnation(
        &self,
        context: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        Ok(Some(context.clone()))
    }

    async fn mark_fencing_rollback(
        &self,
        _: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        self.record("r1");
        Ok(self
            .lost
            .unwrap_or_else(|| Confirmed::Applied(cause.unwrap_or(RollbackCause::Deadline))))
    }

    async fn schedule_retry(
        &self,
        _: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        assert_eq!(ready_at_ms, self.expected_retry_at_ms.unwrap_or(100));
        self.record("retry");
        Ok(self.retry_result.unwrap_or(Confirmed::Applied(())))
    }

    fn arm_retry_wake(&self, wake_at: tokio::time::Instant, ready_at_ms: i64) {
        self.armed_retry_wakes
            .lock()
            .unwrap()
            .push((wake_at, ready_at_ms));
    }
}

#[async_trait::async_trait]
impl SandboxOperationEffects for Execution {
    type Receipt = ();
    type RollbackReceipt = u64;

    async fn create(
        &self,
        _: &OperationContext,
        path: CreatePath,
    ) -> Result<Self::Receipt, PhaseBError> {
        self.phase_b(match path {
            CreatePath::Prepared => "prepared",
            CreatePath::Cold => "cold",
        })
    }

    async fn pause(&self, _: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        self.phase_b("pause")
    }

    async fn revive(&self, _: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        if let Some(delay) = self.revive_delay {
            tokio::time::sleep(delay).await;
        }
        self.phase_b("revive")
    }

    async fn update_image(&self, _: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        let receipt = self.phase_b("update");
        if let Some(hook) = &self.image_hook {
            hook();
        }
        receipt
    }

    async fn resume_retirement(
        &self,
        _: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.record("retire");
        Ok(Confirmed::Replayed(()))
    }

    async fn fence_and_confirm(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, Self::RollbackReceipt)>, ExecError> {
        self.record("r2");
        assert_eq!(ctx.lease.phase, OpExecPhase::FencingRollback);
        let authority = QuiescenceAuthority {
            action_key: ctx.quiescence_key().as_str().into(),
            runtime_generation: ctx.runtime_generation,
            owner_member: ctx.lease.owner_member.clone(),
            owner_epoch: ctx.owner_epoch,
        };
        let evidence = match &ctx.quiescence_target {
            QuiescenceTarget::RetainedRuntime {
                runtime_id,
                boot_id,
                home_identity,
            } => QuiescenceEvidence::RetainedRuntime {
                authority,
                runtime_id: runtime_id.clone(),
                boot_id: boot_id.clone(),
                home_identity: home_identity.clone(),
                suspend_dispatch_closed: true,
                original_runtime_ready: !self.pending,
            },
            target => QuiescenceEvidence::Allocation {
                authority,
                target: target.clone(),
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods: usize::from(self.pending),
            },
        };
        Ok(QuiescenceProof::confirm(ctx, evidence).map(|proof| (proof, ctx.runtime_generation)))
    }

    async fn commit_phase_c(
        &self,
        ctx: &OperationContext,
        _: Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        assert_eq!(ctx.lease.phase, OpExecPhase::Executing);
        self.record("c");
        Ok(Confirmed::Applied(()))
    }

    async fn commit_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        generation: Self::RollbackReceipt,
        _: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        assert!(proof.matches(ctx));
        assert_eq!(generation, ctx.runtime_generation);
        self.record("r3");
        Ok(Confirmed::Applied(()))
    }
}

fn operation(op_kind: MajorOpKind) -> OperationContext {
    let budget_ms = i64::try_from(op_kind.hard_deadline().as_millis()).unwrap();
    OperationContext {
        sandbox_id: SandboxId("sbx-operation-fixture".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "op-fixture".into(),
            op_kind,
            "member-a".into(),
            100 - budget_ms,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 2,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation-fixture".into(),
            claim: None,
            controller: None,
        },
    }
}

#[tokio::test(start_paused = true)]
async fn native_home_retry_keeps_the_original_due_time_when_mint_finishes_later() {
    use tokio::time::{sleep, Instant};

    let mut ctx = operation(MajorOpKind::ProvisionSandbox);
    ctx.lease.deadline_at_ms = 60_000;
    for (ready_after, class) in [(30, None), (6, Some("plain"))] {
        let started = Instant::now();
        let clock = || i64::try_from(started.elapsed().as_millis()).unwrap();
        let execution = Execution {
            expected_retry_at_ms: Some(i64::try_from(ready_after).unwrap() * 1_000),
            ..Execution::default()
        };
        let effect = async {
            let home = async {
                sleep(Duration::from_secs(5)).await;
                Err::<(), _>(PhaseBError::RetryNativeHomeAt {
                    ready_at: started + Duration::from_secs(ready_after),
                    class,
                })
            };
            let (result, ()) = tokio::join!(home, sleep(Duration::from_secs(15)));
            result
        };
        let result = FencedTimeoutGuard::new(&execution, &clock)
            .run::<(), QuiescenceProof>(
                &ctx,
                effect,
                async |_| panic!("retry must not attempt provider rollback"),
                async |()| panic!("a pending Home must not publish success"),
                async |_, _| panic!("a pending Home must not publish rollback"),
            )
            .await
            .unwrap();
        assert_eq!(result, Outcome::RetryScheduled);
        assert_eq!(execution.steps.into_inner().unwrap(), ["retry"]);
        assert_eq!(started.elapsed(), Duration::from_secs(15));
    }
}

#[tokio::test]
async fn admitted_sandbox_kind_selects_one_handler() {
    use MajorOpKind::*;
    for (kind, steps) in [
        (ClaimPreparedSandbox, &["prepared", "c"][..]),
        (ProvisionSandbox, &["cold", "c"]),
        (PauseSandbox, &["pause", "c"]),
        (ReviveSandbox, &["revive", "c"]),
        (UpdateSandboxImage, &["update", "c"]),
        (RetireSandbox, &["retire"]),
    ] {
        let execution = Execution::default();
        let dispatcher = SandboxOperationDispatcher::new(&execution, &|| 1, &execution);
        assert_eq!(
            dispatcher.run(&operation(kind)).await.unwrap(),
            Outcome::Published
        );
        assert_eq!(execution.steps.into_inner().unwrap(), steps);
    }

    let mut child = operation(RemoveWorkspace);
    child.resource = OperationResource::Workspace("workspace-fixture".into());
    let execution = Execution::default();
    let dispatcher = SandboxOperationDispatcher::new(&execution, &|| 1, &execution);
    assert!(matches!(
        dispatcher.run(&child).await,
        Err(ExecError::Store(SandboxStoreError::InvalidTransaction(_)))
    ));
    assert!(execution.steps.into_inner().unwrap().is_empty());
}

#[tokio::test]
async fn rollback_requires_current_custody_and_zero_pods() {
    let op = operation(MajorOpKind::ReviveSandbox);
    for (lost, pending, expected, steps) in [
        (None, false, Outcome::RolledBack, &["r1", "r2", "r3"][..]),
        (None, true, Outcome::AwaitingQuiescence, &["r1", "r2"]),
        (
            Some(Confirmed::StaleFence),
            false,
            Outcome::StaleFence,
            &["r1"],
        ),
        (
            Some(Confirmed::Superseded),
            false,
            Outcome::Superseded,
            &["r1"],
        ),
    ] {
        let execution = Execution {
            lost,
            pending,
            ..Execution::default()
        };
        let dispatcher = SandboxOperationDispatcher::new(&execution, &|| 100, &execution);
        assert_eq!(dispatcher.run(&op).await.unwrap(), expected);
        assert_eq!(execution.steps.into_inner().unwrap(), steps);
    }
}

#[tokio::test(start_paused = true)]
async fn cold_revival_allows_slow_completion_but_fences_timeout_and_refusal() {
    let mut op = operation(MajorOpKind::ReviveSandbox);
    op.lease = ActiveOpLease::successor(
        None,
        "revive-original".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        0,
    )
    .unwrap();
    for (delay, error, elapsed, outcome, steps) in [
        (195, None, 195, Outcome::Published, &["revive", "c"][..]),
        (345, None, 345, Outcome::Published, &["revive", "c"]),
        (479, None, 479, Outcome::Published, &["revive", "c"]),
        (540, None, 480, Outcome::RolledBack, &["r1", "r2", "r3"]),
        (
            3,
            Some(PhaseBError::Fatal),
            3,
            Outcome::RolledBack,
            &["revive", "r1", "r2", "r3"],
        ),
    ] {
        let execution = Execution {
            revive_delay: Some(Duration::from_secs(delay)),
            error,
            ..Execution::default()
        };
        let start = tokio::time::Instant::now();
        let clock = || i64::try_from(start.elapsed().as_millis()).unwrap();
        let dispatcher = SandboxOperationDispatcher::new(&execution, &clock, &execution);
        assert_eq!(dispatcher.run(&op).await.unwrap(), outcome);
        assert_eq!(start.elapsed(), Duration::from_secs(elapsed));
        assert_eq!(execution.steps.into_inner().unwrap(), steps);
    }
}

#[tokio::test]
async fn dispatcher_separates_retry_failure_and_custody_loss() {
    let op = operation(MajorOpKind::ReviveSandbox);
    for (error, expected, steps) in [
        (
            PhaseBError::RetryAfter(Duration::from_secs(30)),
            Outcome::RetryScheduled,
            &["revive", "retry"][..],
        ),
        (
            PhaseBError::Fatal,
            Outcome::RolledBack,
            &["revive", "r1", "r2", "r3"],
        ),
        (PhaseBError::CustodyLost, Outcome::Superseded, &["revive"]),
    ] {
        let execution = Execution {
            error: Some(error),
            ..Execution::default()
        };
        let dispatcher = SandboxOperationDispatcher::new(&execution, &|| 1, &execution);
        assert_eq!(dispatcher.run(&op).await.unwrap(), expected);
        assert_eq!(execution.steps.into_inner().unwrap(), steps);
    }

    let execution = Execution {
        error: Some(PhaseBError::RetainedRuntimeUnverified),
        ..Execution::default()
    };
    let dispatcher = SandboxOperationDispatcher::new(&execution, &|| 1, &execution);
    assert!(matches!(
        dispatcher.run(&op).await,
        Err(ExecError::Store(
            SandboxStoreError::RetainedRuntimeUnverified
        ))
    ));
    assert_eq!(execution.steps.into_inner().unwrap(), ["revive"]);
}

#[tokio::test(start_paused = true)]
async fn retry_scheduled_arms_local_wake_hint_only_when_confirmed() {
    let mut ctx = operation(MajorOpKind::ProvisionSandbox);
    ctx.lease.deadline_at_ms = 60_000;
    let started = tokio::time::Instant::now();
    let clock = || i64::try_from(started.elapsed().as_millis()).unwrap();

    for (result, expected_outcome, expect_wake) in [
        (Confirmed::Applied(()), Outcome::RetryScheduled, true),
        (Confirmed::Replayed(()), Outcome::RetryScheduled, true),
        (Confirmed::StaleFence, Outcome::StaleFence, false),
        (Confirmed::Superseded, Outcome::Superseded, false),
    ] {
        let execution = Execution {
            retry_result: Some(result),
            expected_retry_at_ms: Some(250),
            ..Execution::default()
        };
        let outcome = FencedTimeoutGuard::new(&execution, &clock)
            .run::<(), QuiescenceProof>(
                &ctx,
                async { Err(PhaseBError::RetryAfter(Duration::from_millis(250))) },
                async |_| panic!("retry must not attempt rollback"),
                async |()| panic!("retry must not publish success"),
                async |_, _| panic!("retry must not publish rollback"),
            )
            .await
            .unwrap();
        assert_eq!(outcome, expected_outcome);
        let wakes = execution.armed_retry_wakes.into_inner().unwrap();
        if expect_wake {
            assert_eq!(wakes, vec![(started + Duration::from_millis(250), 250)]);
        } else {
            assert!(wakes.is_empty());
        }
    }
}

async fn ready_image_ownership() -> Arc<OwnershipCoordinator> {
    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, PROTOCOL_VERSION,
    };
    OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::default()),
        Member {
            instance_id: "member-a".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    )
    .await
    .unwrap()
}

fn sampled_clock(samples: &[i64]) -> impl Fn() -> i64 + Send + Sync + '_ {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let index = AtomicUsize::new(0);
    move || samples[index.fetch_add(1, Ordering::Relaxed).min(samples.len() - 1)]
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn tracked_image_dispatch_refuses_ties_late_receipts_and_terminal_expiry() {
    use layer2_core::agent_ownership::{LifecycleLeaseClaim, LifecycleResource};
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let mut ctx = operation(MajorOpKind::UpdateSandboxImage);
    ctx.lease.lease_until_ms = 50;

    // A configured dispatcher cannot even poll the provider without a matching tracker.
    let ownership = ready_image_ownership().await;
    let mut foreign = ctx.clone();
    foreign.lease.owner_member = "foreign-member".into();
    let execution = Execution::default();
    let dispatcher =
        SandboxOperationDispatcher::new(&execution, &|| panic!("no tracker clock"), &execution)
            .with_renewal(&ownership, &store);
    assert_eq!(dispatcher.run(&foreign).await.unwrap(), Outcome::Superseded);
    assert!(execution.steps.lock().unwrap().is_empty());

    // Entry wall, biased custody race, post-effect custody, guard wall, Phase C custody.
    for (samples, expected, steps) in [
        (&[1, 50][..], Outcome::Superseded, &[][..]),
        (&[1, 1, 50][..], Outcome::Superseded, &["update"][..]),
        (&[1, 1, 1, 1, 50][..], Outcome::Superseded, &["update"][..]),
        (&[1][..], Outcome::Published, &["update", "c"][..]),
    ] {
        let ownership = ready_image_ownership().await;
        let execution = Execution::default();
        let clock = sampled_clock(samples);
        let dispatcher = SandboxOperationDispatcher::new(&execution, &clock, &execution)
            .with_renewal(&ownership, &store);
        assert_eq!(dispatcher.run(&ctx).await.unwrap(), expected);
        assert_eq!(*execution.steps.lock().unwrap(), steps);
    }

    // A ready effect can displace its own watch before returning. Its receipt cannot publish.
    let ownership = ready_image_ownership().await;
    let successor = LifecycleLeaseClaim {
        resource: LifecycleResource::Sandbox,
        resource_id: ctx.resource_id().to_owned(),
        status: OperationStatus::Rotating.as_str().to_owned(),
        lease: ctx.lease.reacquire_expired(50).unwrap(),
    };
    let moved = ownership.clone();
    let execution = Execution {
        image_hook: Some(Box::new(move || {
            moved.track_lifecycle_lease(successor.clone()).unwrap();
        })),
        ..Execution::default()
    };
    let dispatcher = SandboxOperationDispatcher::new(&execution, &|| 1, &execution)
        .with_renewal(&ownership, &store);
    assert_eq!(dispatcher.run(&ctx).await.unwrap(), Outcome::Superseded);
    assert_eq!(*execution.steps.lock().unwrap(), ["update"]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn tracked_image_rollback_uses_exact_readback_and_fresh_terminal_custody() {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (_, admitted) = store
        .seed_worker_image_update_fixture(&target, false, "member-a")
        .await;
    assert_eq!(
        store
            .sandbox_phases("rotating")
            .mark_fencing_rollback(&admitted, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused),
    );
    let persisted = store
        .read_admitted_sandbox_operation(
            &admitted.sandbox_id,
            layer2_core::sandbox_shard_id(admitted.sandbox_id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted.lease.phase, OpExecPhase::FencingRollback);
    let expiry = persisted.lease.lease_until_ms;
    let live = expiry - 1;
    let mut changed = persisted.clone();
    changed.owner_epoch += 1;
    let mut earlier = persisted.clone();
    earlier.lease.lease_until_ms -= 1;

    // Reread identity precedes clock and tracking. The race then samples the
    // persisted expiry, and Phase R reads current custody again after the proof.
    for (ctx, samples, expected, steps) in [
        (
            &changed,
            &[live][..],
            Outcome::AwaitingQuiescence,
            &["r1"][..],
        ),
        (
            &persisted,
            &[expiry][..],
            Outcome::AwaitingQuiescence,
            &["r1"][..],
        ),
        (
            &persisted,
            &[live, expiry][..],
            Outcome::AwaitingQuiescence,
            &["r1"][..],
        ),
        (
            &persisted,
            &[live, live, expiry][..],
            Outcome::Superseded,
            &["r1", "r2"][..],
        ),
        (
            &earlier,
            &[live][..],
            Outcome::RolledBack,
            &["r1", "r2", "r3"][..],
        ),
    ] {
        let ownership = ready_image_ownership().await;
        let execution = Execution::default();
        let clock = sampled_clock(samples);
        let dispatcher = SandboxOperationDispatcher::new(&execution, &clock, &execution)
            .with_renewal(&ownership, &store);
        assert_eq!(dispatcher.run(ctx).await.unwrap(), expected);
        assert_eq!(*execution.steps.lock().unwrap(), steps);
    }
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn tracked_revive_checks_fresh_custody_before_forward_publication() {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let mut ctx = operation(MajorOpKind::ReviveSandbox);
    ctx.lease.lease_until_ms = 50;

    // The clock samples entry, the biased custody race, post-effect custody,
    // the timeout guard, and then fresh Phase C custody.
    for (samples, expected, steps) in [
        (&[1, 50][..], Outcome::Superseded, &[][..]),
        (&[1, 1, 50][..], Outcome::Superseded, &["revive"][..]),
        (&[1, 1, 1, 1, 50][..], Outcome::Superseded, &["revive"][..]),
        (&[1][..], Outcome::Published, &["revive", "c"][..]),
    ] {
        let ownership = ready_image_ownership().await;
        let execution = Execution::default();
        let clock = sampled_clock(samples);
        let dispatcher = SandboxOperationDispatcher::new(&execution, &clock, &execution)
            .with_renewal(&ownership, &store);
        assert_eq!(dispatcher.run(&ctx).await.unwrap(), expected, "{samples:?}");
        assert_eq!(*execution.steps.lock().unwrap(), steps, "{samples:?}");
    }
    database.drop().await.unwrap();
}

#[test]
fn persisted_sandbox_status_keeps_exact_worker_projection() {
    for (kind, status) in [
        (
            MajorOpKind::ClaimPreparedSandbox,
            OperationStatus::Provisioning,
        ),
        (MajorOpKind::ProvisionSandbox, OperationStatus::Provisioning),
        (MajorOpKind::PauseSandbox, OperationStatus::Pausing),
        (MajorOpKind::ReviveSandbox, OperationStatus::Reviving),
        (MajorOpKind::UpdateSandboxImage, OperationStatus::Rotating),
        (MajorOpKind::RetireSandbox, OperationStatus::Retiring),
    ] {
        assert_eq!(persisted_sandbox_status(kind).unwrap(), status);
    }
    assert!(matches!(
        persisted_sandbox_status(MajorOpKind::RemoveWorkspace),
        Err(SandboxStoreError::InvalidTransaction(
            "Sandbox worker received a child operation"
        ))
    ));
}
