//! Dispatch admitted Sandbox operations from their persisted kind and phase.

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus as OperationStatus};
use layer2_core::sandbox::store::SandboxStoreError;

use super::fenced_timeout::{
    Confirmed, ExecError, FencedTimeoutGuard, OperationContext, OperationResource, Outcome,
    PhaseBError, QuiescenceProof, RollbackCause, TimeoutPersistence,
};

pub(crate) fn persisted_sandbox_status(
    kind: MajorOpKind,
) -> Result<OperationStatus, SandboxStoreError> {
    Ok(match kind {
        MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox => {
            OperationStatus::Provisioning
        }
        MajorOpKind::PauseSandbox => OperationStatus::Pausing,
        MajorOpKind::ReviveSandbox => OperationStatus::Reviving,
        MajorOpKind::UpdateSandboxImage => OperationStatus::Rotating,
        MajorOpKind::RetireSandbox => OperationStatus::Retiring,
        _ => {
            return Err(SandboxStoreError::InvalidTransaction(
                "Sandbox worker received a child operation",
            ));
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CreatePath {
    Prepared,
    Cold,
}

/// Operation owners supply the Phase B effects and the local terminal writes.
/// All effect methods receive the same immutable admission identity on replay.
#[async_trait::async_trait]
pub(crate) trait SandboxOperationEffects: Send + Sync {
    type Receipt: Send;

    async fn create(
        &self,
        ctx: &OperationContext,
        path: CreatePath,
    ) -> Result<Self::Receipt, PhaseBError>;
    async fn pause(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError>;
    async fn revive(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError>;
    async fn update_image(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError>;

    /// Retire seals locally in admission. This checks the confirmed seal and
    /// settlement only. The debt workers own the external retirement effects.
    async fn resume_retirement(
        &self,
        ctx: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    async fn fence_and_confirm(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<QuiescenceProof>, ExecError>;

    async fn commit_phase_c(
        &self,
        ctx: &OperationContext,
        receipt: Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    async fn commit_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError>;
}

pub(crate) struct SandboxOperationDispatcher<'a, E> {
    timeout: FencedTimeoutGuard<'a>,
    effects: &'a E,
}

impl<'a, E: SandboxOperationEffects> SandboxOperationDispatcher<'a, E> {
    pub(crate) fn new(
        store: &'a dyn TimeoutPersistence,
        now_ms: &'a (dyn Fn() -> i64 + Send + Sync),
        effects: &'a E,
    ) -> Self {
        Self {
            timeout: FencedTimeoutGuard::new(store, now_ms),
            effects,
        }
    }

    pub(crate) async fn run(&self, ctx: &OperationContext) -> Result<Outcome, ExecError> {
        use MajorOpKind::*;
        let operation = ctx.lease.op_kind;
        if !matches!(ctx.resource, OperationResource::Sandbox)
            || !matches!(
                operation,
                ClaimPreparedSandbox
                    | ProvisionSandbox
                    | PauseSandbox
                    | ReviveSandbox
                    | UpdateSandboxImage
                    | RetireSandbox
            )
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "Sandbox dispatcher received a child operation",
            )
            .into());
        }

        if operation == RetireSandbox {
            return Ok(match self.effects.resume_retirement(ctx).await? {
                Confirmed::Applied(()) | Confirmed::Replayed(()) => Outcome::Published,
                Confirmed::StaleFence => Outcome::StaleFence,
                Confirmed::Superseded => Outcome::Superseded,
            });
        }
        self.timeout
            .run(
                ctx,
                async {
                    match operation {
                        ClaimPreparedSandbox => {
                            self.effects.create(ctx, CreatePath::Prepared).await
                        }
                        ProvisionSandbox => self.effects.create(ctx, CreatePath::Cold).await,
                        PauseSandbox => self.effects.pause(ctx).await,
                        ReviveSandbox => self.effects.revive(ctx).await,
                        UpdateSandboxImage => self.effects.update_image(ctx).await,
                        _ => unreachable!("only timed Sandbox operations reach Phase B"),
                    }
                },
                async |rollback| self.effects.fence_and_confirm(rollback).await,
                async |receipt| self.effects.commit_phase_c(ctx, receipt).await,
                async |proof, cause| {
                    let mut rollback = ctx.clone();
                    rollback.lease.phase = OpExecPhase::FencingRollback;
                    self.effects.commit_phase_r(&rollback, proof, cause).await
                },
            )
            .await
    }
}

#[cfg(test)]
pub(in crate::sandbox) mod tests {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{
        QuiescenceAuthority, QuiescenceEvidence, QuiescenceTarget,
    };
    use crate::sandbox::worker_tests::harness::fenced_mongo::{allocation_proof, Fixture};
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::SandboxId;
    use mongodb::bson::doc;
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Default)]
    struct Execution {
        steps: Mutex<Vec<&'static str>>,
        error: Option<PhaseBError>,
        pending: bool,
        lost: Option<Confirmed<RollbackCause>>,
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
                Some(PhaseBError::Fatal) => Err(PhaseBError::Fatal),
            }
        }
    }

    #[async_trait::async_trait]
    impl TimeoutPersistence for Execution {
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
            assert_eq!(ready_at_ms, 100);
            self.record("retry");
            Ok(Confirmed::Applied(()))
        }
    }

    #[async_trait::async_trait]
    impl SandboxOperationEffects for Execution {
        type Receipt = ();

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
        ) -> Result<Option<QuiescenceProof>, ExecError> {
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
            ))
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
            _: RollbackCause,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            assert!(proof.matches(ctx));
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

    #[tokio::test]
    async fn retry_does_not_extend_the_deadline() {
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
        ] {
            let execution = Execution {
                error: Some(error),
                ..Execution::default()
            };
            let dispatcher = SandboxOperationDispatcher::new(&execution, &|| 1, &execution);
            assert_eq!(dispatcher.run(&op).await.unwrap(), expected);
            assert_eq!(execution.steps.into_inner().unwrap(), steps);
        }
    }

    struct TimedOutRevive<'a> {
        fixture: &'a Fixture,
        surviving_pods: usize,
    }

    #[async_trait::async_trait]
    impl SandboxOperationEffects for TimedOutRevive<'_> {
        type Receipt = ();

        async fn create(&self, _: &OperationContext, _: CreatePath) -> Result<(), PhaseBError> {
            panic!("unexpected creation");
        }
        async fn pause(&self, _: &OperationContext) -> Result<(), PhaseBError> {
            panic!("unexpected pause");
        }
        async fn revive(&self, _: &OperationContext) -> Result<(), PhaseBError> {
            panic!("expired revive must not issue effects");
        }
        async fn update_image(&self, _: &OperationContext) -> Result<(), PhaseBError> {
            panic!("unexpected update");
        }
        async fn resume_retirement(
            &self,
            _: &OperationContext,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("unexpected retirement");
        }
        async fn fence_and_confirm(
            &self,
            ctx: &OperationContext,
        ) -> Result<Option<QuiescenceProof>, ExecError> {
            assert_eq!(
                self.fixture.read_lease().await.phase,
                OpExecPhase::FencingRollback
            );
            Ok(allocation_proof(ctx, self.surviving_pods))
        }
        async fn commit_phase_c(
            &self,
            _: &OperationContext,
            _: (),
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("expired revive must not publish successful completion");
        }
        async fn commit_phase_r(
            &self,
            ctx: &OperationContext,
            proof: QuiescenceProof,
            cause: RollbackCause,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            self.fixture
                .store
                .sandbox_phases("reviving")
                .commit_rollback_phase(ctx, proof, cause, doc! { "$set": { "status": "paused" } })
                .await
        }
    }

    pub(in crate::sandbox) async fn assert_elapsed_waits_for_pods(fixture: &Fixture) {
        let worker = fixture.worker().await;
        let mut effects = TimedOutRevive {
            fixture,
            surviving_pods: 1,
        };
        let outcome = worker
            .execute_admitted(&fixture.store, &fixture.ctx, &effects)
            .await
            .unwrap();
        assert_eq!(outcome, Outcome::AwaitingQuiescence);
        let mut rollback = fixture.ctx.clone();
        rollback.lease = fixture.read_lease().await;
        assert_eq!(rollback.lease.op_fence, fixture.ctx.lease.op_fence);
        assert_eq!(
            rollback.lease.deadline_at_ms,
            fixture.ctx.lease.deadline_at_ms
        );
        assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);

        effects.surviving_pods = 0;
        let outcome = worker
            .execute_admitted(&fixture.store, &rollback, &effects)
            .await
            .unwrap();
        assert_eq!(outcome, Outcome::RolledBack);
        let row = fixture
            .rows
            .find_one(doc! { "_id": rollback.resource_id() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("status").unwrap(), "paused");
        assert_eq!(
            row.get_document("record")
                .unwrap()
                .get_str("status")
                .unwrap(),
            "paused"
        );
    }
}
