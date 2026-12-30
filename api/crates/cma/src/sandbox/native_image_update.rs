//! Physical effects for the persisted target and anchored rollback legs.

use std::sync::Arc;
use std::time::Duration;

use cma_operation_runner::fenced_timeout::image_recovery::{
    classify_image_recovery, ImageRecoveryFailure,
};
use cma_operation_runner::fenced_timeout::image_update::{
    execute_image_update_target, ImageUpdateTargetPort,
};
use cma_sandbox_ops::worker::lifecycle::{
    image_update_admission::{
        image_resume_scope_matches, image_resume_transition_matches, image_update_confirmed,
        image_update_leg_admitted, ImageLaunchPermit, ImagePermitPredecessor,
        ImagePermitPreparation, ImageUpdateConfirmation, ImageUpdateLeg, ImageUpdateRefusal,
    },
    image_update_refusal::{
        confirm_image_suspend_replay, observe_image_permit_preparation,
        observe_image_update_provider_refusal, observe_image_update_store_refusal,
        observe_nonexecuting_suspend_refusal,
    },
    image_update_reopen::image_reopen_publication_allowed,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxCredentialAuthority};
use layer3_adapter::{
    AdapterError, NonexecutingRecoveryVerification, RetainedStartupPolicyPredecessor,
    RuntimeAdoptionRequest, RuntimeHandle, RuntimeStatus, RuntimeTransitionAction,
    RuntimeTransitionPermit, SandboxAdapter,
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

struct ImageUpdateTarget<'a> {
    update: &'a NativeImageUpdate,
    context: &'a OperationContext,
    sandbox: &'a Sandbox,
    original: &'a RuntimeAdoptionRequest,
    target_image: &'a str,
    generation: u64,
}

impl ImageUpdateTargetPort for ImageUpdateTarget<'_> {
    type Permit = ImageUpdatePermit;
    type StoppedProvider = RetainedStartupPolicyPredecessor;
    type Boot = (RuntimeHandle, RuntimeStatus, OperationContext);
    type Error = PhaseBError;

    async fn read_start_target(&self) -> Result<Option<Self::Permit>, Self::Error> {
        self.update
            .read_permit(self.context, ImageUpdateEffect::StartTarget)
            .await
    }

    fn read_original_stop(&self) -> Result<Option<Self::StoppedProvider>, Self::Error> {
        super::worker::stopped_sandbox_provider(self.context)
    }

    async fn suspend_original(&self) -> Result<(), Self::Error> {
        self.update
            .suspend_original(
                self.context,
                self.sandbox,
                self.original,
                ImageUpdateEffect::SuspendOriginal,
            )
            .await
    }

    async fn reserve_start_target(&self) -> Result<Self::Permit, Self::Error> {
        self.update
            .reserve_permit(self.context, self.original, ImageUpdateEffect::StartTarget)
            .await
    }

    async fn boot_target(&self, permit: Self::Permit) -> Result<Self::Boot, Self::Error> {
        self.update
            .boot(
                self.context,
                self.sandbox,
                self.original,
                &permit,
                self.target_image,
                self.generation,
            )
            .await
    }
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
            if !image_reopen_publication_allowed(ImageUpdateLeg::Target, receipt.attempt) {
                return Ok(Confirmed::Superseded);
            }
            self.commit_reopen(ctx, receipt, None).await
        })
    }

    // formal: blocked — Await rollback once, then map the classifier's two failure variants to Store errors. | fenced_timeout::image_recovery::image_rollback_keeps_evidence_and_distinguishes_failures
    pub(in crate::sandbox) async fn fence_and_recover(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, ImageUpdateRollbackReceipt)>, ExecError> {
        classify_image_recovery(self.recover(ctx).await).map_err(|failure| {
            match failure {
                ImageRecoveryFailure::RetainedRuntimeUnverified => {
                    SandboxStoreError::RetainedRuntimeUnverified
                }
                ImageRecoveryFailure::ProviderFinalityMissing => SandboxStoreError::Unavailable(
                    "retained image rollback requires exact provider finality".into(),
                ),
            }
            .into()
        })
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
                if !image_reopen_publication_allowed(ImageUpdateLeg::Rollback, receipt.attempt) {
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
        if !image_update_leg_admitted(ctx.lease.op_kind, ctx.lease.phase, ImageUpdateLeg::Target) {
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
            .map_err(adapter_error)?;
        let (runtime, observed, context) = execute_image_update_target(&ImageUpdateTarget {
            update: self,
            context: ctx,
            sandbox: &sandbox,
            original: &original,
            target_image: &target.target_image,
            generation: target.generation,
        })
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
        let prior = match self.read_permit(ctx, effect).await? {
            Some(permit) if !matches!(effect, ImageUpdateEffect::SuspendTarget) => {
                return Ok(permit);
            }
            prior => prior,
        };
        let key = ctx.keys().supervisor_operation_key(effect.key());
        let action = effect.action();
        super::worker::require_sandbox_provider_placement(ctx)?;
        // Target rollback reads the running spec and its version together,
        // after loading the stored permit.
        let transition = self
            .adapter
            .prepare_runtime_transition(predecessor, key.as_str(), action)
            .await;
        let preparation = observe_image_permit_preparation(transition, prior)
            .map_err(|error| adapter_error(*error))?;
        let (transition, prior) = match preparation {
            ImagePermitPreparation::Prepared(transition, prior) => (transition, prior),
            // The target can have entered Suspended while its Pod is still
            // terminating. The pinned path can check exact stop finality.
            ImagePermitPreparation::Replay(permit) => return Ok(permit),
        };
        let predecessor = if action == RuntimeTransitionAction::Resume {
            let scoped = super::worker::stopped_sandbox_provider(ctx)?.filter(|proof| {
                let home_identity = predecessor
                    .spec
                    .home_volume
                    .as_ref()
                    .and_then(|home| home.identity().ok());
                image_resume_scope_matches(
                    predecessor.generation,
                    predecessor.expected_image.as_deref(),
                    home_identity.as_deref(),
                    proof.generation,
                    &proof.image,
                    &proof.home_identity,
                )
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
            if !image_resume_transition_matches(
                &transition.controller_uid,
                &transition.resource_version,
                &observed.uid,
                &observed.resource_version,
            ) {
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
        let confirmed = match prior {
            Some(prior) => {
                self.store
                    .refresh_image_update_suspend_permit(ctx, effect, &prior, &proposed)
                    .await
            }
            None => {
                self.store
                    .image_update_permit(ctx, effect, Some(&proposed))
                    .await
            }
        };
        confirmed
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
        if confirm_image_suspend_replay(prior.is_some(), async {
            self.adapter.verify_suspended_runtime(source).await
        })
        .await
        {
            return Ok(());
        }
        let provider = self.adapter.runtime_recovery().ok_or(PhaseBError::Fatal)?;
        let verification = NonexecutingRecoveryVerification {
            source: source.clone(),
            provider_plan: recovery.proof.provider_plan.clone(),
            provider_plan_sha256: recovery.proof.provider_plan_sha256.clone(),
        };
        let retry_refusal = |error| phase_b_refusal(observe_nonexecuting_suspend_refusal(&error));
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
                .refresh_image_update_suspend_permit(ctx, effect, prior, &proposed)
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
            .map_err(adapter_error)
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
}

// formal: core — Project the exact transaction variant and payload through image_update_confirmed. | image_update_admission::confirmation_preserves_exact_values_and_absence
fn confirmed_image_update_value<T>(confirmation: Confirmed<T>) -> Option<T> {
    image_update_confirmed(match confirmation {
        Confirmed::Applied(value) => ImageUpdateConfirmation::Applied(value),
        Confirmed::Replayed(value) => ImageUpdateConfirmation::Replayed(value),
        Confirmed::StaleFence => ImageUpdateConfirmation::StaleFence,
        Confirmed::Superseded => ImageUpdateConfirmation::Superseded,
    })
}

// formal: no decision — Borrow every field of the stored transition and its optional predecessor.
fn launch_permit_identity(permit: &ImageUpdatePermit) -> ImageLaunchPermit<'_> {
    let ImageUpdatePermit {
        transition,
        predecessor,
    } = permit;
    let RuntimeTransitionPermit {
        runtime,
        generation,
        controller_uid,
        resource_version,
        operation_id,
        action,
    } = transition;
    let resume = match action {
        RuntimeTransitionAction::Suspend => false,
        RuntimeTransitionAction::Resume => true,
    };
    ImageLaunchPermit {
        runtime: runtime.as_str(),
        generation: *generation,
        uid: controller_uid,
        revision: resource_version,
        operation: operation_id,
        resume,
        predecessor: predecessor.as_ref().map(|predecessor| {
            let RetainedStartupPolicyPredecessor {
                uid,
                resource_version,
                request_sha256,
                home_identity,
                image,
                generation,
                journal_recovery,
            } = predecessor;
            ImagePermitPredecessor {
                uid,
                revision: resource_version,
                digest: request_sha256,
                home: home_identity,
                image,
                generation: *generation,
                journal_recovery: *journal_recovery,
            }
        }),
    }
}

fn confirmed_permit(
    permit: Confirmed<Option<ImageUpdatePermit>>,
) -> Result<Option<ImageUpdatePermit>, PhaseBError> {
    confirmed_image_update_value(permit).ok_or(PhaseBError::CustodyLost)
}

fn store_error(error: SandboxStoreError) -> PhaseBError {
    phase_b_refusal(observe_image_update_store_refusal(&error))
}

pub(super) fn classify_adapter_error(error: &AdapterError) -> PhaseBError {
    phase_b_refusal(observe_image_update_provider_refusal(error))
}

fn phase_b_refusal(refusal: ImageUpdateRefusal) -> PhaseBError {
    match refusal {
        ImageUpdateRefusal::CustodyLost => PhaseBError::CustodyLost,
        ImageUpdateRefusal::RetryAfterSeconds(seconds) => {
            PhaseBError::RetryAfter(Duration::from_secs(seconds))
        }
        ImageUpdateRefusal::Fatal => PhaseBError::Fatal,
    }
}

fn adapter_error(error: AdapterError) -> PhaseBError {
    classify_adapter_error(&error)
}

#[cfg(test)]
mod tests {
    use super::{classify_adapter_error, AdapterError, Duration, PhaseBError};
    use layer3_adapter::RuntimeTargetStartupExit;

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
        assert!(matches!(classify_adapter_error(&exit), PhaseBError::Fatal));
        assert!(matches!(
            classify_adapter_error(&AdapterError::Unavailable("pending".into())),
            PhaseBError::RetryAfter(delay) if delay == Duration::from_secs(1)
        ));
        assert!(matches!(
            classify_adapter_error(&AdapterError::StaleFence { current_fence: 9 }),
            PhaseBError::CustodyLost
        ));
    }
}
