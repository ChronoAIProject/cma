//! Physical effects for the persisted target and anchored rollback legs.

use std::sync::Arc;
use std::time::Duration;

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxCredentialAuthority};
use layer3_adapter::{
    AdapterError, NonexecutingRecoveryVerification, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeStatus, RuntimeTransitionAction, SandboxAdapter,
};

use super::funding::SandboxFundingAdapter;
use super::runtime_attachment::recovery_runtime_request;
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

mod boot;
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
    context: OperationContext,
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
    context: OperationContext,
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
        self.reopen(boot, ReopenAttempt::UpdateTarget).await
    }

    pub(in crate::sandbox) fn commit_target<'a>(
        &'a self,
        ctx: &'a OperationContext,
        receipt: ImageUpdateReceipt,
    ) -> futures_util::future::BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
        Box::pin(async move {
            if receipt.attempt != ReopenAttempt::UpdateTarget {
                return Ok(Confirmed::Superseded);
            }
            self.commit_reopen(ctx, receipt, None).await
        })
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
            Err(PhaseBError::RetainedRuntimeUnverified) => {
                Err(SandboxStoreError::RetainedRuntimeUnverified.into())
            }
            Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => {
                Err(SandboxStoreError::Unavailable(
                    "retained image rollback requires exact provider finality".into(),
                )
                .into())
            }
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
        let original = recovery_runtime_request(&sandbox, &target.original, &self.deployment)
            .map_err(|error| self.adapter_error(&error))?;
        let permit = match self
            .read_permit(ctx, ImageUpdateEffect::StartTarget)
            .await?
        {
            Some(permit) => permit,
            None => {
                if super::worker::stopped_sandbox_provider(ctx)?.is_none() {
                    self.suspend_original(
                        ctx,
                        &sandbox,
                        &original,
                        ImageUpdateEffect::SuspendOriginal,
                    )
                    .await?;
                }
                self.reserve_permit(ctx, &original, ImageUpdateEffect::StartTarget)
                    .await?
            }
        };
        let (runtime, observed, context) = self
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
            context,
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
            .map_err(|error| self.adapter_error(&error))?;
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
                    .map_err(|error| self.adapter_error(&error))?,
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

    async fn suspend_original(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        source: &RuntimeAdoptionRequest,
        effect: ImageUpdateEffect,
    ) -> Result<(), PhaseBError> {
        let Some(recovery) = &sandbox.lifecycle.unpublished_recovery else {
            return self.suspend(ctx, source, effect).await;
        };
        sandbox
            .require_unpublished_runtime_quiescence()
            .map_err(|_| PhaseBError::RetryAfter(Duration::from_secs(1)))?;
        if recovery.proof.boot_id.is_some() {
            return self.suspend(ctx, source, effect).await;
        }

        // A confirmed Suspend may already have removed the original Pod before
        // its reply was lost. Only accept exact provider absence on replay.
        let prior = self.read_permit(ctx, effect).await?;
        if prior.is_some() && self.adapter.verify_suspended_runtime(source).await.is_ok() {
            return Ok(());
        }
        let provider = self.adapter.runtime_recovery().ok_or(PhaseBError::Fatal)?;
        let verification = NonexecutingRecoveryVerification {
            source: source.clone(),
            provider_plan: recovery.proof.provider_plan.clone(),
            provider_plan_sha256: recovery.proof.provider_plan_sha256.clone(),
        };
        let retry_refusal = |error| match error {
            AdapterError::StaleFence { .. } => PhaseBError::CustodyLost,
            _ => PhaseBError::RetryAfter(Duration::from_secs(1)),
        };
        // Refused read-only evidence must not reserve a stale controller RV.
        provider
            .verify_nonexecuting_recovery(&verification)
            .await
            .map_err(retry_refusal)?;
        let permit = if let Some(prior) = &prior {
            super::worker::require_sandbox_provider_placement(ctx)?;
            let transition = self
                .adapter
                .prepare_runtime_transition(
                    source,
                    &prior.transition.operation_id,
                    RuntimeTransitionAction::Suspend,
                )
                .await
                .map_err(retry_refusal)?;
            let proposed = ImageUpdatePermit {
                transition,
                predecessor: None,
            };
            self.store
                .refresh_unpublished_suspend_permit(ctx, effect, prior, &proposed)
                .await
                .map_err(store_error)
                .and_then(confirmed_permit)?
                .ok_or(PhaseBError::CustodyLost)?
        } else {
            self.reserve_permit(ctx, source, effect).await?
        };
        let current = self
            .store
            .read_image_update_unlaunched_source(ctx)
            .await
            .map_err(store_error)?;
        if current.as_ref().is_none_or(|(current, _, _)| {
            current.lifecycle.unpublished_recovery.as_deref() != Some(recovery.as_ref())
                || current.lifecycle.home != sandbox.lifecycle.home
                || current.lifecycle.suspended_runtime != sandbox.lifecycle.suspended_runtime
                || current.runtime.is_some()
        }) || self.read_permit(ctx, effect).await?.as_ref() != Some(&permit)
        {
            return Err(PhaseBError::CustodyLost);
        }
        super::worker::require_sandbox_provider_placement(ctx)?;
        provider
            .suspend_nonexecuting_recovery(&verification, &permit.transition)
            .await
            .map_err(retry_refusal)?;
        self.adapter
            .verify_suspended_runtime(source)
            .await
            .map_err(|error| self.adapter_error(&error))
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
            .map_err(|error| self.adapter_error(&error))?;
        // A successful suspend acknowledgement is not evidence of Pod absence.
        self.adapter
            .verify_suspended_runtime(runtime)
            .await
            .map_err(|error| self.adapter_error(&error))
    }

    fn adapter_error(&self, error: &AdapterError) -> PhaseBError {
        classify_adapter_error(error, self.funding.checks_current_spending())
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

fn classify_adapter_error(error: &AdapterError, checks_spending: bool) -> PhaseBError {
    match error {
        AdapterError::StaleFence { .. } => PhaseBError::CustodyLost,
        AdapterError::RuntimePodAuthorityLost if checks_spending => PhaseBError::CustodyLost,
        AdapterError::Unavailable(_) => PhaseBError::RetryAfter(Duration::from_secs(1)),
        _ => PhaseBError::Fatal,
    }
}

#[cfg(test)]
mod tests {
    use super::{classify_adapter_error, AdapterError, Duration, PhaseBError};
    use layer3_adapter::RuntimeTargetStartupExit;

    #[test]
    fn post_admission_pod_authority_loss_is_distinct_from_standing() {
        use crate::sandbox::funding::FundingError;
        use crate::sandbox::worker::lifecycle::support::{
            retained_phase_b_error, spending_phase_b_error,
        };

        let lost = AdapterError::RuntimePodAuthorityLost.context("fixture provider mutation");
        assert!(matches!(
            retained_phase_b_error(lost.clone(), true),
            PhaseBError::CustodyLost
        ));
        assert!(matches!(
            classify_adapter_error(&lost, true),
            PhaseBError::CustodyLost
        ));
        assert!(matches!(
            retained_phase_b_error(lost.clone(), false),
            PhaseBError::Fatal
        ));
        assert!(matches!(
            classify_adapter_error(&lost, false),
            PhaseBError::Fatal
        ));
        assert!(matches!(
            spending_phase_b_error(FundingError::Unfunded("fixture restriction".into())),
            PhaseBError::Fatal
        ));
        assert!(matches!(
            spending_phase_b_error(FundingError::Retryable("fixture outage".into())),
            PhaseBError::RetryAfter(delay) if delay == Duration::from_secs(1)
        ));
    }

    #[test]
    fn target_startup_exit_refuses_immediately_while_unavailable_retries() {
        let exit = AdapterError::RuntimeTargetStartupExited(RuntimeTargetStartupExit {
            sandbox_uid: "sbx-uid-1".into(),
            pod_uid: "pod-uid-6".into(),
            generation: 6,
            target_image: format!("localhost:5000/cma-runtime@sha256:{}", "b".repeat(64)),
            container_id: format!("containerd://{}", "a".repeat(64)),
            exit_code: 2,
            reason: Some("Error".into()),
        });
        assert!(matches!(
            classify_adapter_error(&exit, false),
            PhaseBError::Fatal
        ));
        assert!(matches!(
            classify_adapter_error(&AdapterError::Unavailable("pending".into()), false),
            PhaseBError::RetryAfter(delay) if delay == Duration::from_secs(1)
        ));
        assert!(matches!(
            classify_adapter_error(&AdapterError::StaleFence { current_fence: 9 }, false),
            PhaseBError::CustodyLost
        ));
    }
}
