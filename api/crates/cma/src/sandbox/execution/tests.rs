use super::*;
use crate::sandbox::worker::fenced_timeout::{
    ProviderObjectVersion, QuiescenceAuthority, QuiescenceEvidence, QuiescenceTarget,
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
    pending: bool,
    lost: Option<Confirmed<RollbackCause>>,
    expected_rollback_cause: Option<RollbackCause>,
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
        if let Some(expected) = self.expected_rollback_cause {
            assert_eq!(cause, Some(expected));
        }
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
        self.phase_b("update")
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
        Ok(QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::Allocation {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().as_str().into(),
                    runtime_generation: ctx.runtime_generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch: ctx.owner_epoch,
                },
                target: ctx.quiescence_target.clone(),
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods: usize::from(self.pending),
            },
        )
        .map(|proof| (proof, ctx.runtime_generation)))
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
async fn phase_b_at_the_wall_deadline_keeps_custody_loss_ahead_of_rollback() {
    use std::sync::atomic::{AtomicI64, Ordering};

    let ctx = operation(MajorOpKind::ReviveSandbox);
    for error in [
        None,
        Some(PhaseBError::Fatal),
        Some(PhaseBError::RetryAfter(Duration::ZERO)),
        Some(PhaseBError::CreateCredentialExpiry),
        Some(PhaseBError::RetainedRuntimeUnverified),
        Some(PhaseBError::CustodyLost),
    ] {
        let lost = matches!(error, Some(PhaseBError::CustodyLost));
        let wall_clock = AtomicI64::new(99);
        let clock = || wall_clock.fetch_add(1, Ordering::Relaxed);
        let execution = Execution {
            error,
            expected_rollback_cause: (!lost).then_some(RollbackCause::Deadline),
            ..Execution::default()
        };
        let dispatcher = SandboxOperationDispatcher::new(&execution, &clock, &execution);
        let (expected, steps): (_, &[_]) = if lost {
            (Outcome::Superseded, &["revive"])
        } else {
            (Outcome::RolledBack, &["revive", "r1", "r2", "r3"])
        };
        assert_eq!(dispatcher.run(&ctx).await.unwrap(), expected);
        assert_eq!(execution.steps.into_inner().unwrap(), steps);
    }
}

#[tokio::test(start_paused = true)]
async fn start_agent_reserves_inline_rollback_before_effect_poll_and_publication() {
    use std::sync::atomic::{AtomicI64, Ordering};

    for (kind, phase, at_ms, expected, steps) in [
        (
            MajorOpKind::StartAgent,
            OpExecPhase::Executing,
            6_999,
            Outcome::RolledBack,
            &["wall", "b", "wall", "r1", "r2", "r3"][..],
        ),
        (
            MajorOpKind::StartAgent,
            OpExecPhase::Executing,
            7_000,
            Outcome::RolledBack,
            &["wall", "r1", "r2", "r3"],
        ),
        (
            MajorOpKind::StartAgent,
            OpExecPhase::FencingRollback,
            6_999,
            Outcome::RolledBack,
            &["r1", "r2", "r3"],
        ),
        (
            MajorOpKind::RestartAgent,
            OpExecPhase::Executing,
            6_999,
            Outcome::Published,
            &["wall", "b", "wall", "c"],
        ),
    ] {
        let mut ctx = operation(kind);
        ctx.lease.deadline_at_ms = 10_000;
        ctx.lease.phase = phase;
        let wall_clock = AtomicI64::new(at_ms);
        let execution = Execution {
            expected_rollback_cause: (kind == MajorOpKind::StartAgent
                && phase == OpExecPhase::Executing)
                .then_some(RollbackCause::Deadline),
            ..Execution::default()
        };
        let clock = || {
            execution.record("wall");
            wall_clock.load(Ordering::Relaxed)
        };
        let effect = async {
            wall_clock.store(8_000, Ordering::Relaxed);
            execution.phase_b("b")
        };
        let outcome = FencedTimeoutGuard::new(&execution, &clock)
            .run(
                &ctx,
                effect,
                async |rollback| execution.fence_and_confirm(rollback).await,
                async |()| execution.commit_phase_c(&ctx, ()).await,
                async |(proof, generation), cause| {
                    let mut rollback = ctx.clone();
                    rollback.lease.phase = OpExecPhase::FencingRollback;
                    execution
                        .commit_phase_r(&rollback, proof, generation, cause)
                        .await
                },
            )
            .await
            .unwrap();
        assert_eq!(outcome, expected);
        assert_eq!(execution.steps.into_inner().unwrap(), steps);
    }
}

#[test]
fn rollback_proof_preserves_provider_object_roles_and_phase() {
    let mut ctx = operation(MajorOpKind::ProvisionSandbox);
    let claim = ProviderObjectVersion {
        uid: "claim".into(),
        resource_version: "7".into(),
    };
    let controller = ProviderObjectVersion {
        uid: "controller".into(),
        resource_version: "8".into(),
    };
    ctx.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "allocation-fixture".into(),
        claim: Some(claim.clone()),
        controller: Some(controller.clone()),
    };
    let proof = |ctx: &OperationContext, target, owner_epoch| {
        QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::Allocation {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().as_str().into(),
                    runtime_generation: ctx.runtime_generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch,
                },
                target,
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods: 0,
            },
        )
    };
    assert!(proof(&ctx, ctx.quiescence_target.clone(), ctx.owner_epoch).is_none());
    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(proof(&ctx, ctx.quiescence_target.clone(), ctx.owner_epoch).is_some());
    assert!(proof(&ctx, ctx.quiescence_target.clone(), ctx.owner_epoch + 1).is_none());
    assert!(proof(
        &ctx,
        QuiescenceTarget::Allocation {
            allocation_id: "allocation-fixture".into(),
            claim: Some(controller),
            controller: Some(claim),
        },
        ctx.owner_epoch,
    )
    .is_none());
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
