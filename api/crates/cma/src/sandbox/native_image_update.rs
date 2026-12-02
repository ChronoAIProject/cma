//! Physical effects for the persisted target and anchored rollback legs.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxCredentialAuthority};
use layer3_adapter::{
    AdapterError, RetainedStartupPolicyUpgrade, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeProvisionRequest, RuntimeStatus, RuntimeStatusRequest, RuntimeTransitionAction,
    SandboxAdapter,
};

use super::funding::SandboxFundingAdapter;
use super::runtime_attachment::retained_runtime_request;
use super::worker::fenced_timeout::{
    Confirmed, ExecError, OperationContext, PhaseBError, QuiescenceProof, RollbackCause,
};
use super::worker::lifecycle::reopen_owned::ReopenAttempt;
use super::worker::lifecycle::DispatchedRetainedReopen;
use super::SandboxCredentialController;
use crate::store::{
    ImageUpdateBatchDispatch, ImageUpdateEffect, ImageUpdatePermit, MongoSandboxCredentialStore,
    MongoSandboxStore,
};

mod reopen;
mod rollback;

pub(crate) struct NativeImageUpdate {
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter>,
    funding: Arc<dyn SandboxFundingAdapter>,
    credentials: Arc<dyn SandboxCredentialController>,
    custody: Arc<MongoSandboxCredentialStore>,
    deployment: String,
}

pub(in crate::sandbox) struct ImageUpdateReceipt {
    dispatch: ImageUpdateBatchDispatch,
    batch: DispatchedRetainedReopen,
    credential: SandboxCredentialAuthority,
    image: String,
    attempt: ReopenAttempt,
}

pub(in crate::sandbox) enum ImageUpdateRollbackReceipt {
    Reopened(Box<ImageUpdateReceipt>),
    Paused(RuntimeBinding),
}

/// The adapter observation must qualify before the caller may dispatch the
/// retained reopen batch or use the receiver in any terminal receipt.
struct ImageUpdateBoot {
    sandbox: Sandbox,
    runtime: RuntimeHandle,
    observed: RuntimeStatus,
    image: String,
}

impl NativeImageUpdate {
    pub(crate) fn new(
        store: Arc<MongoSandboxStore>,
        adapter: Arc<dyn SandboxAdapter>,
        funding: Arc<dyn SandboxFundingAdapter>,
        credentials: Arc<dyn SandboxCredentialController>,
        custody: Arc<MongoSandboxCredentialStore>,
        deployment: String,
    ) -> Self {
        Self {
            store,
            adapter,
            funding,
            credentials,
            custody,
            deployment,
        }
    }

    pub(in crate::sandbox) async fn execute_target(
        &self,
        ctx: &OperationContext,
    ) -> Result<ImageUpdateReceipt, PhaseBError> {
        let boot = self.boot_target(ctx).await?;
        self.reopen(ctx, boot, ReopenAttempt::UpdateTarget).await
    }

    pub(in crate::sandbox) async fn commit_target(
        &self,
        ctx: &OperationContext,
        receipt: ImageUpdateReceipt,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if receipt.attempt != ReopenAttempt::UpdateTarget {
            return Ok(Confirmed::Superseded);
        }
        self.commit_reopen(ctx, receipt, None).await
    }

    pub(in crate::sandbox) async fn fence_and_recover(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, ImageUpdateRollbackReceipt)>, ExecError> {
        match self.recover(ctx).await {
            Ok(result) => Ok(result),
            Err(
                PhaseBError::CustodyLost
                | PhaseBError::RetryAfter(_)
                | PhaseBError::RetryNativeHomeAt { .. },
            ) => Ok(None),
            Err(PhaseBError::Fatal) => Err(SandboxStoreError::Unavailable(
                "retained image rollback requires exact provider finality".into(),
            )
            .into()),
        }
    }

    pub(in crate::sandbox) async fn commit_rollback(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        receipt: ImageUpdateRollbackReceipt,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        match receipt {
            ImageUpdateRollbackReceipt::Reopened(receipt) => {
                if !matches!(receipt.attempt, ReopenAttempt::UpdateRollback { .. }) {
                    return Ok(Confirmed::Superseded);
                }
                self.commit_reopen(ctx, *receipt, Some((proof, cause)))
                    .await
            }
            ImageUpdateRollbackReceipt::Paused(suspended) => {
                self.store
                    .publish_image_update_paused(ctx, suspended, proof, cause)
                    .await
            }
        }
    }

    async fn boot_target(&self, ctx: &OperationContext) -> Result<ImageUpdateBoot, PhaseBError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Err(PhaseBError::CustodyLost);
        }
        let (sandbox, target) = self
            .store
            .read_image_update_target(ctx)
            .await
            .map_err(store_error)?
            .ok_or(PhaseBError::CustodyLost)?;
        self.credentials
            .require_lifecycle_restore(&sandbox)
            .await
            .map_err(|_| PhaseBError::Fatal)?;
        let original = retained_runtime_request(&sandbox, &target.original, &self.deployment)
            .map_err(adapter_error)?;
        let permit = match self
            .read_permit(ctx, ImageUpdateEffect::StartTarget)
            .await?
        {
            Some(permit) => permit,
            None => {
                if super::worker::stopped_sandbox_provider(ctx)?.is_none() {
                    self.suspend(ctx, &original, ImageUpdateEffect::SuspendOriginal)
                        .await?;
                }
                self.reserve_permit(ctx, &original, ImageUpdateEffect::StartTarget)
                    .await?
            }
        };
        let (runtime, observed) = self
            .boot(
                ctx,
                &sandbox,
                &original,
                &permit,
                &target.target_image,
                target.generation,
            )
            .await?;
        tracing::info!(
            sandbox_id = %sandbox.id, operation_id = %ctx.lease.op_id,
            original_image = %target.original.runtime_version, target_image = %target.target_image,
            generation = observed.generation, boot_id = %observed.boot_id,
            home_identity = %observed.home_identity, deadline_at_ms = ctx.lease.deadline_at_ms,
            "Image update target boot confirmed"
        );
        Ok(ImageUpdateBoot {
            sandbox,
            runtime,
            observed,
            image: target.target_image,
        })
    }

    async fn read_permit(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
    ) -> Result<Option<ImageUpdatePermit>, PhaseBError> {
        self.store
            .image_update_permit(ctx, effect, None)
            .await
            .map_err(store_error)
            .and_then(confirmed_permit)
    }

    async fn reserve_permit(
        &self,
        ctx: &OperationContext,
        predecessor: &RuntimeAdoptionRequest,
        effect: ImageUpdateEffect,
    ) -> Result<ImageUpdatePermit, PhaseBError> {
        if let Some(permit) = self.read_permit(ctx, effect).await? {
            return Ok(permit);
        }
        let key = ctx.keys().supervisor_operation_key(effect.key());
        let action = effect.action();
        super::worker::require_sandbox_provider_placement(ctx)?;
        let transition = self
            .adapter
            .prepare_runtime_transition(predecessor, key.as_str(), action)
            .await
            .map_err(adapter_error)?;
        let predecessor = if action == RuntimeTransitionAction::Resume {
            let scoped = super::worker::stopped_sandbox_provider(ctx)?.filter(|proof| {
                proof.generation == predecessor.generation
                    && predecessor.expected_image.as_ref() == Some(&proof.image)
                    && predecessor.spec.home_volume.as_ref().is_some_and(|home| {
                        home.identity()
                            .is_ok_and(|identity| identity == proof.home_identity)
                    })
            });
            let observed = match scoped {
                Some(proof) => proof,
                None => self
                    .adapter
                    .retained_startup_policy()
                    .ok_or(PhaseBError::Fatal)?
                    .inspect_retained_startup_policy(predecessor)
                    .await
                    .map_err(adapter_error)?,
            };
            if observed.uid != transition.controller_uid
                || observed.resource_version != transition.resource_version
            {
                return Err(PhaseBError::RetryAfter(Duration::from_secs(1)));
            }
            Some(observed)
        } else {
            None
        };
        let proposed = ImageUpdatePermit {
            transition,
            predecessor,
        };
        super::worker::require_sandbox_provider_placement(ctx)?;
        self.store
            .image_update_permit(ctx, effect, Some(&proposed))
            .await
            .map_err(store_error)
            .and_then(confirmed_permit)?
            .ok_or(PhaseBError::CustodyLost)
    }

    async fn suspend(
        &self,
        ctx: &OperationContext,
        runtime: &RuntimeAdoptionRequest,
        effect: ImageUpdateEffect,
    ) -> Result<(), PhaseBError> {
        let permit = self.reserve_permit(ctx, runtime, effect).await?;
        super::worker::require_sandbox_provider_placement(ctx)?;
        self.adapter
            .suspend_runtime_with_permit(runtime, &permit.transition)
            .await
            .map_err(adapter_error)?;
        // A successful suspend acknowledgement is not evidence of Pod absence.
        self.adapter
            .verify_suspended_runtime(runtime)
            .await
            .map_err(adapter_error)
    }

    async fn boot(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeAdoptionRequest,
        permit: &ImageUpdatePermit,
        image: &str,
        generation: u64,
    ) -> Result<(RuntimeHandle, RuntimeStatus), PhaseBError> {
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(PhaseBError::Fatal)?;
        let identity = home.identity().map_err(|_| PhaseBError::Fatal)?;
        let mut spec = original.spec.clone();
        spec.runtime_image = Some(image.to_owned());
        let predecessor = permit.predecessor.as_ref().ok_or(PhaseBError::Fatal)?;
        spec.retained_journal_recovery = Some(predecessor.journal_recovery);
        let mut successor = RuntimeProvisionRequest::new(generation, spec);
        let mut funding_basis = sandbox.clone();
        funding_basis.runtime = None;
        funding_basis.lifecycle.runtime_generation_high_water = generation;
        successor.funded_until = self
            .funding
            .ensure_coverage(&funding_basis, SystemTime::now())
            .await
            .map_err(|_| PhaseBError::RetryAfter(Duration::from_secs(1)))?;
        let effect = match ctx.lease.phase {
            OpExecPhase::Executing => ImageUpdateEffect::StartTarget,
            OpExecPhase::FencingRollback => ImageUpdateEffect::StartAnchor,
        };
        if super::worker::image_update_replay_permit(ctx, effect)?
            .is_some_and(|replay| &replay != permit)
        {
            return Err(PhaseBError::CustodyLost);
        }
        // Funding can outlast this attempt's lease or the leg's deadline.
        // Recheck the admitted permit before calling the provider.
        if self.read_permit(ctx, effect).await?.as_ref() != Some(permit) {
            return Err(PhaseBError::CustodyLost);
        }
        super::worker::require_sandbox_provider_placement(ctx)?;
        let runtime = self
            .adapter
            .retained_startup_policy()
            .ok_or(PhaseBError::Fatal)?
            .upgrade_retained_runtime_policy(
                original,
                &successor,
                &RetainedStartupPolicyUpgrade {
                    operation_id: &permit.transition.operation_id,
                    predecessor,
                    target_image: image,
                    successor_generation: generation,
                    journal_recovery: predecessor.journal_recovery,
                },
            )
            .await
            .map_err(adapter_error)?;
        if runtime != original.handle {
            return Err(PhaseBError::Fatal);
        }
        let observed = self
            .adapter
            .runtime_status(&runtime)
            .await
            .map_err(adapter_error)?;
        observed
            .validate_for(&RuntimeStatusRequest {
                sandbox_id: sandbox.id.to_string(),
                generation,
                home_identity: identity,
            })
            .map_err(adapter_error)?;
        if !observed.installation_ready
            || observed.restore_pending
            || sandbox
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.boot_id.as_ref())
                == Some(&observed.boot_id)
        {
            return Err(PhaseBError::Fatal);
        }
        Ok((runtime, observed))
    }
}

fn confirmed_permit(
    permit: Confirmed<Option<ImageUpdatePermit>>,
) -> Result<Option<ImageUpdatePermit>, PhaseBError> {
    match permit {
        Confirmed::Applied(permit) | Confirmed::Replayed(permit) => Ok(permit),
        Confirmed::StaleFence | Confirmed::Superseded => Err(PhaseBError::CustodyLost),
    }
}

fn store_error(error: SandboxStoreError) -> PhaseBError {
    match error {
        SandboxStoreError::Conflict | SandboxStoreError::NotFound => PhaseBError::CustodyLost,
        SandboxStoreError::Unavailable(_) => PhaseBError::RetryAfter(Duration::from_secs(1)),
        _ => PhaseBError::Fatal,
    }
}

fn adapter_error(error: AdapterError) -> PhaseBError {
    match error {
        AdapterError::StaleFence { .. } => PhaseBError::CustodyLost,
        AdapterError::Unavailable(_) => PhaseBError::RetryAfter(Duration::from_secs(1)),
        _ => PhaseBError::Fatal,
    }
}
