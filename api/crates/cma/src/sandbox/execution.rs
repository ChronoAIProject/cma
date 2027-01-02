//! Dispatch admitted Sandbox operations from their persisted kind and phase.

use crate::store::MongoSandboxStore;
use cma_operation_runner::fenced_timeout::pause_rules::{
    effect_with_current_custody, rollback_receiver_scope,
};
use cma_operation_runner::fenced_timeout::sandbox_dispatch_rules::{
    dispatch_effect_route, dispatch_live_rollback, dispatch_rollback_race, dispatch_rollback_read,
    dispatch_rollback_source, dispatch_terminal, dispatch_tracker, forward_race_output,
    sandbox_dispatch, DispatchEffectRoute, DispatchRollbackSource, ForwardRace, SandboxDispatch,
    SandboxEffect,
};
use cma_operation_runner::receiver::sandbox_worker_status;
use layer2_core::agent_ownership::{OwnershipCoordinator, TrackedLifecycleLease};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus as OperationStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use std::future::Future;
use std::sync::{Arc, Mutex};

use super::fenced_timeout::{
    constructed, Confirmed, ExecError, FencedTimeoutGuard, OperationContext, Outcome, PhaseBError,
    QuiescenceProof, RollbackCause, TimeoutPersistence,
};

use super::scheduling::receiver_authority::SandboxDispatchAuthority;

#[path = "execution/renewal.rs"]
mod renewal;
use renewal::wait_for_custody_loss;

// formal: blocked — Map the exact Runner sandbox_worker_status projection to the local status or original child-operation refusal. | Cross-crate typed projection | The receiving error is constructed only for the absent exact status. | sandbox::worker::execution::tests::persisted_sandbox_status_keeps_exact_worker_projection
pub(crate) fn persisted_sandbox_status(
    kind: MajorOpKind,
) -> Result<OperationStatus, SandboxStoreError> {
    sandbox_worker_status(kind).ok_or(SandboxStoreError::InvalidTransaction(
        "Sandbox worker received a child operation",
    ))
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

    // formal: blocked — Run the original future through dispatch_effect_route; the direct dispatcher test and the scoped production image sweep exercise both ports. | Async future and receiver authority | The actual receiver scope owns the effect and its missing result; the direct port polls the original future. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::live_lease::worker_stack::image_update_reopens_after_a_slow_target_boot_on_two_mib_sweep_workers
    async fn run_effect<F: Future>(&self, effect: F) -> Option<F::Output> {
        match dispatch_effect_route(self.authority) {
            DispatchEffectRoute::Scoped(authority) => authority.run(effect).await,
            DispatchEffectRoute::Direct => Some(effect.await),
        }
    }

    // formal: blocked — Apply the proved dispatch, tracking, custody, refresh and publication decisions in order; the two tracked_image cases exercise ready ties and both terminal custody refusals. | Async ports and biased races | The real tracker, timer, receiver scope and transactional write are awaited in the original order. | sandbox::worker::execution::tests::tracked_image_rollback_uses_exact_readback_and_fresh_terminal_custody
    pub(crate) async fn run(&self, ctx: &OperationContext) -> Result<Outcome, ExecError> {
        let (status, effect, track_execution) =
            match sandbox_dispatch(&ctx.resource, ctx.lease.op_kind, ctx.lease.phase) {
                SandboxDispatch::ChildResource => {
                    return Err(SandboxStoreError::InvalidTransaction(
                        "Sandbox dispatcher received a child operation",
                    )
                    .into());
                }
                SandboxDispatch::ChildOperation => {
                    return Err(SandboxStoreError::InvalidTransaction(
                        "Sandbox worker received a child operation",
                    )
                    .into());
                }
                SandboxDispatch::Retirement => {
                    return Ok(self
                        .effects
                        .resume_retirement(ctx)
                        .await?
                        .resolve(Outcome::Published));
                }
                SandboxDispatch::Timed {
                    status,
                    effect,
                    track_execution,
                } => (status, effect, track_execution),
            };
        let execution = if track_execution {
            match dispatch_tracker(self.renewal.is_some(), self.track(ctx, status)) {
                Ok(lease) => lease,
                Err(outcome) => return Ok(outcome),
            }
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
                        match effect {
                            SandboxEffect::PreparedCreate => self.effects.create(ctx, CreatePath::Prepared).await,
                            SandboxEffect::ColdCreate => self.effects.create(ctx, CreatePath::Cold).await,
                            SandboxEffect::Pause => self.effects.pause(ctx).await,
                            SandboxEffect::Revive => self.effects.revive(ctx).await,
                            SandboxEffect::UpdateImage => self.effects.update_image(ctx).await,
                        }
                    });
                    let race = tokio::select! {
                        biased;
                        () = async {
                            wait_for_custody_loss(lease.as_deref(), self.now_ms).await;
                            #[cfg(feature = "qualification-hooks")]
                            cma_qualification::warm_pool::global()
                                .wait_until_not_held(ctx.sandbox_id.as_str())
                                .await;
                        } => ForwardRace::CustodyLost,
                        output = self.run_effect(effect) => ForwardRace::Effect(output),
                    };
                    let output = forward_race_output(race)?;
                    effect_with_current_custody(output, self.current(ctx, &lease).is_some())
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
                    if let DispatchRollbackSource::Read((_, store)) = dispatch_rollback_source(self.renewal) {
                        let id = &rollback.sandbox_id;
                        let shard = layer2_core::sandbox_shard_id(id.as_str());
                        let observed = store.read_admitted_sandbox_operation(id, shard).await?;
                        let Some(persisted) = dispatch_rollback_read(&rollback, observed) else {
                            return Ok(None);
                        };
                        let Some(live) = dispatch_live_rollback(persisted, (self.now_ms)()) else {
                            return Ok(None);
                        };
                        rollback.lease.lease_until_ms = live.lease.lease_until_ms;
                    }
                    let lease = match dispatch_tracker(self.renewal.is_some(), self.track(&rollback, status)) {
                        Ok(lease) => lease,
                        Err(_) => return Ok(None),
                    };
                    *tracking.lock().unwrap() = lease.clone();
                    let observed = tokio::select! {
                        biased;
                        () = wait_for_custody_loss(lease.as_deref(), self.now_ms) => None,
                        output = self.run_effect(constructed(|| self.effects.fence_and_confirm(&rollback))) => output,
                    };
                    dispatch_rollback_race(observed)
                },
                async |receipt| {
                    let current = self.current(ctx, &tracking.lock().unwrap());
                    match dispatch_terminal(current, receipt) {
                        Ok((current, receipt)) => self.effects.commit_phase_c(&current, receipt).await,
                        Err(disposition) => Ok(disposition),
                    }
                },
                async |(proof, receipt), cause| {
                    let mut rollback = ctx.clone();
                    rollback.lease.phase = OpExecPhase::FencingRollback;
                    let current = self.current(&rollback, &tracking.lock().unwrap());
                    match dispatch_terminal(current, (proof, receipt, cause)) {
                        Ok((current, (proof, receipt, cause))) => self.effects.commit_phase_r(&current, proof, receipt, cause).await,
                        Err(disposition) => Ok(disposition),
                    }
                },
            )
            .await
    }
}

#[cfg(test)]
#[path = "execution/tests.rs"]
mod tests;
