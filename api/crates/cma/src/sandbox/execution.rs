//! Dispatch admitted Sandbox operations from their persisted kind and phase.

use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{
    LifecycleLeaseClaim, LifecycleResource, OwnershipCoordinator, TrackedLifecycleLease,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus as OperationStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    type RollbackReceipt: Send;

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
    ) -> Result<Option<(QuiescenceProof, Self::RollbackReceipt)>, ExecError>;

    async fn commit_phase_c(
        &self,
        ctx: &OperationContext,
        receipt: Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    async fn commit_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        receipt: Self::RollbackReceipt,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError>;
}

pub(crate) struct SandboxOperationDispatcher<'a, E> {
    timeout: FencedTimeoutGuard<'a>,
    now_ms: &'a (dyn Fn() -> i64 + Send + Sync),
    renewal: Option<(&'a OwnershipCoordinator, &'a MongoSandboxStore)>,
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
            now_ms,
            renewal: None,
            effects,
        }
    }

    pub(crate) fn with_renewal(
        mut self,
        ownership: &'a OwnershipCoordinator,
        store: &'a MongoSandboxStore,
    ) -> Self {
        self.renewal = Some((ownership, store));
        self
    }

    pub(crate) async fn run(&self, ctx: &OperationContext) -> Result<Outcome, ExecError> {
        use MajorOpKind::*;
        let operation = ctx.lease.op_kind;
        if !matches!(ctx.resource, OperationResource::Sandbox) {
            return Err(SandboxStoreError::InvalidTransaction(
                "Sandbox dispatcher received a child operation",
            )
            .into());
        }
        let status = persisted_sandbox_status(operation)?;

        if operation == RetireSandbox {
            return Ok(match self.effects.resume_retirement(ctx).await? {
                Confirmed::Applied(()) | Confirmed::Replayed(()) => Outcome::Published,
                Confirmed::StaleFence => Outcome::StaleFence,
                Confirmed::Superseded => Outcome::Superseded,
            });
        }
        let execution = if ctx.lease.phase == OpExecPhase::Executing {
            let lease = self.track(ctx, status);
            if self.renewal.is_some() && lease.is_none() {
                return Ok(Outcome::Superseded);
            }
            lease
        } else {
            None
        };
        let tracking = Mutex::new(execution);
        self.timeout
            .run(
                ctx,
                async {
                    let lease = tracking.lock().unwrap().clone();
                    let effect = async {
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
                    };
                    tokio::select! {
                        biased;
                        () = wait_for_custody_loss(lease.as_deref(), self.now_ms) => {
                            Err(PhaseBError::CustodyLost)
                        }
                        output = effect => {
                            if self.current(ctx, &lease).is_none() {
                                Err(PhaseBError::CustodyLost)
                            } else {
                                output
                            }
                        }
                    }
                },
                async |rollback| {
                    let mut rollback = rollback.clone();
                    if let Some((_, store)) = self.renewal {
                        let id = &rollback.sandbox_id;
                        let shard = layer2_core::sandbox_shard_id(id.as_str());
                        let Some(persisted) =
                            store.read_admitted_sandbox_operation(id, shard).await?
                        else {
                            return Ok(None);
                        };
                        rollback.lease.lease_until_ms = persisted.lease.lease_until_ms;
                        if persisted != rollback
                            || persisted.lease.lease_until_ms <= (self.now_ms)()
                        {
                            return Ok(None);
                        }
                    }
                    let lease = self.track(&rollback, status);
                    if self.renewal.is_some() && lease.is_none() {
                        return Ok(None);
                    }
                    *tracking.lock().unwrap() = lease.clone();
                    tokio::select! {
                        biased;
                        () = wait_for_custody_loss(lease.as_deref(), self.now_ms) => Ok(None),
                        output = self.effects.fence_and_confirm(&rollback) => output,
                    }
                },
                async |receipt| {
                    let Some(current) = self.current(ctx, &tracking.lock().unwrap()) else {
                        return Ok(Confirmed::Superseded);
                    };
                    self.effects.commit_phase_c(&current, receipt).await
                },
                async |(proof, receipt), cause| {
                    let mut rollback = ctx.clone();
                    rollback.lease.phase = OpExecPhase::FencingRollback;
                    let Some(current) = self.current(&rollback, &tracking.lock().unwrap()) else {
                        return Ok(Confirmed::Superseded);
                    };
                    self.effects
                        .commit_phase_r(&current, proof, receipt, cause)
                        .await
                },
            )
            .await
    }

    fn track(
        &self,
        ctx: &OperationContext,
        status: OperationStatus,
    ) -> Option<Arc<TrackedLifecycleLease>> {
        self.renewal?
            .0
            .track_lifecycle_lease(LifecycleLeaseClaim {
                resource: LifecycleResource::Sandbox,
                resource_id: ctx.resource_id().to_owned(),
                status: status.as_str().to_owned(),
                lease: ctx.lease.clone(),
            })
            .ok()
    }

    fn current(
        &self,
        original: &OperationContext,
        tracked: &Option<Arc<TrackedLifecycleLease>>,
    ) -> Option<OperationContext> {
        let Some((renewal, _)) = self.renewal else {
            return Some(original.clone());
        };
        if !renewal.is_ready() {
            return None;
        }
        let confirmed = tracked.as_ref()?.subscribe().borrow().clone()?;
        let mut current = original.clone();
        current.lease.lease_until_ms = confirmed.lease.lease_until_ms;
        (current.lease == confirmed.lease && current.lease.lease_until_ms > (self.now_ms)())
            .then_some(current)
    }
}

async fn wait_for_custody_loss(
    registration: Option<&TrackedLifecycleLease>,
    now_ms: &(dyn Fn() -> i64 + Send + Sync),
) {
    let Some(registration) = registration else {
        return std::future::pending().await;
    };
    let mut watch = registration.subscribe();
    loop {
        let Some(until) = watch
            .borrow_and_update()
            .as_ref()
            .map(|claim| claim.lease.lease_until_ms)
        else {
            return;
        };
        let remaining = until.saturating_sub(now_ms());
        if remaining <= 0 {
            return;
        }
        tokio::select! {
            changed = watch.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(remaining as u64)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{
        QuiescenceAuthority, QuiescenceEvidence, QuiescenceTarget,
    };
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::SandboxId;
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
}
