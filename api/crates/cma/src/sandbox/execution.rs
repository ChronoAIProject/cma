//! Dispatch admitted Sandbox operations from their persisted kind and phase.

use crate::store::MongoSandboxStore;
use cma_operation_runner::fenced_timeout::pause_rules::{effect_with_current_custody, rollback_receiver_scope};
use layer2_core::agent_ownership::{OwnershipCoordinator, TrackedLifecycleLease};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus as OperationStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use std::future::Future;
use std::sync::{Arc, Mutex};

use super::fenced_timeout::{
    constructed, Confirmed, ExecError, FencedTimeoutGuard, OperationContext, OperationResource,
    Outcome, PhaseBError, QuiescenceProof, RollbackCause, TimeoutPersistence,
};

use super::scheduling::receiver_authority::SandboxDispatchAuthority;

use cma_sandbox_ops::sandbox_operation_renewal::{self as renewal, wait_for_custody_loss};

// formal: core — Map unsupported worker operations to the existing store error. | receiver::sandbox_worker_status
pub(crate) fn persisted_sandbox_status(
    kind: MajorOpKind,
) -> Result<OperationStatus, SandboxStoreError> {
    cma_operation_runner::receiver::sandbox_worker_status(kind).ok_or(
        SandboxStoreError::InvalidTransaction("Sandbox worker received a child operation"),
    )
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
    fn supports_operation(&self, _operation: MajorOpKind) -> bool {
        true
    }

    /// Prove the retained source is stopped and the current leg has no
    /// admitted launch. This authorizes provider work only.
    async fn prove_stopped_source(
        &self,
        _ctx: &OperationContext,
        _current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<layer3_adapter::RetainedStartupPolicyPredecessor>, PhaseBError> {
        Ok(None)
    }

    async fn qualify_observed_receiver(
        &self,
        ctx: &OperationContext,
    ) -> Result<OperationContext, SandboxStoreError> {
        Ok(ctx.clone())
    }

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
    authority: Option<&'a SandboxDispatchAuthority>,
    effects: &'a E,
}

impl<E: SandboxOperationEffects> SandboxOperationDispatcher<'_, E> {
    // formal: core — Register the exact original claim with the current renewal coordinator. | cma_sandbox_ops::sandbox_operation_renewal::track
    fn track(
        &self,
        ctx: &OperationContext,
        status: OperationStatus,
    ) -> Option<Arc<TrackedLifecycleLease>> {
        renewal::track(self.renewal?.0, ctx, status)
    }

    // formal: core — Forward the selected coordinator, original operation, known watch and clock. | cma_sandbox_ops::sandbox_operation_renewal::current
    fn current(
        &self,
        original: &OperationContext,
        tracked: &Option<Arc<TrackedLifecycleLease>>,
    ) -> Option<OperationContext> {
        renewal::current(
            self.renewal.map(|(coordinator, _)| coordinator),
            original,
            tracked.as_deref(),
            self.now_ms,
        )
    }
}

impl<'a, E: SandboxOperationEffects> SandboxOperationDispatcher<'a, E> {
    pub(crate) fn new(
        store: &'a dyn TimeoutPersistence<Error = SandboxStoreError>,
        now_ms: &'a (dyn Fn() -> i64 + Send + Sync),
        effects: &'a E,
    ) -> Self {
        Self {
            timeout: FencedTimeoutGuard::new(store, now_ms),
            now_ms,
            renewal: None,
            authority: None,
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

    pub(super) fn with_receiver_authority(
        mut self,
        authority: Option<&'a SandboxDispatchAuthority>,
    ) -> Self {
        self.authority = authority;
        self
    }

    async fn run_effect<F: Future>(&self, effect: F) -> Option<F::Output> {
        match self.authority {
            Some(authority) => authority.run(effect).await,
            None => Some(effect.await),
        }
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
        let tracking = &tracking;
        self.timeout
            .run(
                ctx,
                constructed(move || async move {
                    let lease = tracking.lock().unwrap().clone();
                    let effect = constructed(move || async move {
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
                    });
                    tokio::select! {
                        biased;
                        () = async {
                            wait_for_custody_loss(lease.as_deref(), self.now_ms).await;
                            #[cfg(feature = "qualification-hooks")]
                            cma_qualification::warm_pool::global()
                                .wait_until_not_held(ctx.sandbox_id.as_str())
                                .await;
                        } => {
                            Err(PhaseBError::CustodyLost)
                        }
                        output = self.run_effect(effect) => {
                            match output {
                                Some(output) => effect_with_current_custody(
                                    output,
                                    self.current(ctx, &lease).is_some(),
                                ),
                                None => Err(PhaseBError::CustodyLost),
                            }
                        }
                    }
                }),
                async |rollback| {
                    // Entering R1 invalidates the executing effect's proof. The
                    // next sweep qualifies the receiver or allocation for R1.
                    if !rollback_receiver_scope(
                        self.authority.is_some(),
                        ctx.lease.phase,
                        rollback.lease.phase,
                    ) {
                        return Ok(None);
                    }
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
                        output = self.run_effect(constructed(|| self.effects.fence_and_confirm(&rollback))) => {
                            output.unwrap_or(Ok(None))
                        },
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
}

#[cfg(test)]
#[path = "execution/tests.rs"]
mod tests;
