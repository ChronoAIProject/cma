//! Physical effects for the persisted target and anchored rollback legs.

use std::sync::Arc;
use std::time::Duration;

use cma_operation_runner::fenced_timeout::{
    image_update::{execute_image_update_target, ImageUpdateTargetPort},
    image_update_rules::{
        confirmed_image_permit, confirmed_image_write, image_effect_failure, image_failure_origin,
        image_leg, ImageFailureOrigin,
        image_permit_request, image_recovery_outcome, image_reopen_receipt,
        inspect_image_predecessor, original_suspend, prepared_image_permit, prepared_predecessor,
        reuse_permit, stopped_home, stopped_provider, unpublished_continuation,
        unpublished_suspend, ImageEffectDecision, ImageEffectFailure, ImageLeg, ImagePermitRequest,
        ImageRecoveryError, OriginalSuspend, PreparedImagePermit, StoppedProvider,
        UnpublishedPermit, UnpublishedSource, UnpublishedStep, UnpublishedSuspend,
    },
};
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

pub(crate) use reopen::{credential_authority_view, credential_source_view};

pub(crate) struct NativeImageUpdate {
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter>,
    funding: Arc<dyn SandboxFundingAdapter>,
    credentials: Arc<dyn SandboxCredentialController>,
    custody: Arc<MongoSandboxCredentialStore>,
    deployment: String,
    owners: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
}

pub(in crate::sandbox) struct ImageUpdateReceipt {
    context: OperationContext,
    dispatch: ImageUpdateBatchDispatch,
    batch: DispatchedRetainedReopen,
    credential: SandboxCredentialAuthority,
    image: String,
    attempt: ReopenAttempt,
}

impl ImageUpdateReceipt {
    // formal: no decision — Project the receipt's original attempt tag.
    fn leg(&self) -> Option<ImageLeg> {
        match self.attempt {
            ReopenAttempt::UpdateTarget => Some(ImageLeg::Target),
            ReopenAttempt::UpdateRollback { .. } => Some(ImageLeg::Anchor),
            ReopenAttempt::Revive => None,
        }
    }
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

struct TargetAttempt<'a> {
    update: &'a NativeImageUpdate,
    context: &'a OperationContext,
    sandbox: &'a Sandbox,
    original: &'a RuntimeAdoptionRequest,
    image: &'a str,
    generation: u64,
}

impl ImageUpdateTargetPort for TargetAttempt<'_> {
    type Permit = ImageUpdatePermit;
    type StoppedProvider = layer3_adapter::RetainedStartupPolicyPredecessor;
    type Boot = (RuntimeHandle, RuntimeStatus, OperationContext);
    type Error = PhaseBError;

    // formal: no decision — Read the fixed forward launch slot.
    async fn read_start_target(&self) -> Result<Option<Self::Permit>, Self::Error> {
        self.update
            .read_permit(self.context, ImageUpdateEffect::StartTarget)
            .await
    }

    // formal: no decision — Read the scoped provider observation for this attempt.
    fn read_original_stop(&self) -> Result<Option<Self::StoppedProvider>, Self::Error> {
        super::worker::stopped_sandbox_provider(self.context)
    }

    // formal: no decision — Forward the admitted original and its suspend role.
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

    // formal: no decision — Forward the admitted original to the fixed forward launch slot.
    async fn reserve_start_target(&self) -> Result<Self::Permit, Self::Error> {
        self.update
            .reserve_permit(self.context, self.original, ImageUpdateEffect::StartTarget)
            .await
    }

    // formal: no decision — Forward the exact confirmed permit and admitted replacement to boot.
    async fn boot_target(&self, permit: Self::Permit) -> Result<Self::Boot, Self::Error> {
        self.update
            .boot(
                self.context,
                self.sandbox,
                self.original,
                &permit,
                self.image,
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
            owners: None,
        }
    }

    pub(super) fn with_agent_owners(
        mut self,
        owners: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    ) -> Self {
        self.owners = owners;
        self
    }

    pub(in crate::sandbox) async fn execute_target(
        &self,
        ctx: &OperationContext,
    ) -> Result<ImageUpdateReceipt, PhaseBError> {
        let boot = self.boot_target(ctx).await?;
        self.reopen(boot, ReopenAttempt::UpdateTarget).await
    }

    // formal: blocked — Commit the target receipt only on its admitted attempt. | Reopen publication | Project the actual attempt to image_reopen_receipt before passing the retained batch to commit_reopen. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::runtime_update_worker_reopens_original_conversation_on_same_pvc_after_lost_ack
    pub(in crate::sandbox) fn commit_target<'a>(
        &'a self,
        ctx: &'a OperationContext,
        receipt: ImageUpdateReceipt,
    ) -> futures_util::future::BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
        Box::pin(async move {
            if !image_reopen_receipt(receipt.leg(), false) {
                return Ok(Confirmed::Superseded);
            }
            self.commit_reopen(ctx, receipt, None).await
        })
    }

    // formal: blocked — Convert provider recovery into a receipt or the original worker error. | Provider execution and cross-crate error projection | Pass the complete provider result to image_recovery_outcome before constructing the Store error. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::expired_rollback_anchor_without_permit_parks_the_stopped_target
    pub(in crate::sandbox) async fn fence_and_recover(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, ImageUpdateRollbackReceipt)>, ExecError> {
        match image_recovery_outcome(self.recover(ctx).await) {
            Ok(result) => Ok(result),
            Err(ImageRecoveryError::Unverified) => {
                Err(SandboxStoreError::RetainedRuntimeUnverified.into())
            }
            Err(ImageRecoveryError::FinalityRequired) => Err(SandboxStoreError::Unavailable(
                "retained image rollback requires exact provider finality".into(),
            )
            .into()),
        }
    }

    // formal: blocked — Publish the restored original or the verified stopped binding. | Reopen and Paused publication | Pass the anchored attempt to image_reopen_receipt before commit_reopen or carry the stopped binding and proof to publish_image_update_paused. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::expired_rollback_anchor_without_permit_parks_the_stopped_target
    pub(in crate::sandbox) async fn commit_rollback(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        receipt: ImageUpdateRollbackReceipt,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        match receipt {
            ImageUpdateRollbackReceipt::Reopened(receipt) => {
                if !image_reopen_receipt(receipt.leg(), true) {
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
        if !matches!(
            image_leg(ctx.lease.op_kind, ctx.lease.phase),
            Some(ImageLeg::Target)
        ) {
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
        let (runtime, observed, context) = execute_image_update_target(&TargetAttempt {
            update: self,
            context: ctx,
            sandbox: &sandbox,
            original: &original,
            image: &target.target_image,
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
        let prior = match reuse_permit(
            ImageUpdatePermit::kind(effect),
            self.read_permit(ctx, effect).await?,
        ) {
            Ok(permit) => return Ok(permit),
            Err(prior) => prior,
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
        let drift = matches!(transition, Err(AdapterError::AdmittedSandboxSpecDrift));
        let (transition, prior) =
            match prepared_image_permit(prior, transition, drift).map_err(adapter_error)? {
                PreparedImagePermit::Prepare { transition, prior } => (transition, prior),
                // The target can have entered Suspended while its Pod is still
                // terminating. The pinned path can check exact stop finality.
                PreparedImagePermit::Retain(permit) => return Ok(permit),
            };
        let predecessor = if inspect_image_predecessor(action) {
            let evidence = super::worker::stopped_sandbox_provider(ctx)?;
            let scoped = stopped_provider(
                predecessor.generation,
                predecessor.expected_image.as_deref(),
                evidence.as_ref().map(|proof| StoppedProvider {
                    source: proof,
                    generation: proof.generation,
                    image: &proof.image,
                    home: &proof.home_identity,
                }),
            )
            .and_then(|source| {
                let identity = predecessor
                    .spec
                    .home_volume
                    .as_ref()
                    .and_then(|home| home.identity().ok());
                stopped_home(source, identity.as_deref())
            });
            let observed = match scoped {
                Some(proof) => proof.clone(),
                None => self
                    .adapter
                    .retained_startup_policy()
                    .ok_or(PhaseBError::Fatal)?
                    .inspect_retained_startup_policy(predecessor)
                    .await
                    .map_err(adapter_error)?,
            };
            if !prepared_predecessor(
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
        let confirmed = match image_permit_request(prior, proposed) {
            ImagePermitRequest::Refresh { prior, proposed } => {
                self.store
                    .refresh_image_update_suspend_permit(ctx, effect, &prior, &proposed)
                    .await
            }
            ImagePermitRequest::Reserve(proposed) => {
                self.store
                    .image_update_permit(ctx, effect, Some(&proposed))
                    .await
            }
        };
        confirmed_image_write(confirmed.map_err(store_error)?).ok_or(PhaseBError::CustodyLost)
    }

    async fn suspend_original(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        source: &RuntimeAdoptionRequest,
        effect: ImageUpdateEffect,
    ) -> Result<(), PhaseBError> {
        let recovery = sandbox.lifecycle.unpublished_recovery.as_deref();
        let quiescent =
            recovery.is_some() && sandbox.require_unpublished_runtime_quiescence().is_ok();
        let recovery = match original_suspend(
            recovery.map(|state| (state, state.proof.boot_id.is_some())),
            quiescent,
        ) {
            OriginalSuspend::Ordinary => return self.suspend(ctx, source, effect).await,
            OriginalSuspend::Retry => return Err(PhaseBError::RetryAfter(Duration::from_secs(1))),
            OriginalSuspend::Inspect(state) => state,
        };

        // A confirmed Suspend may already have removed the original Pod before
        // its reply was lost. Only accept exact provider absence on replay.
        let prior = self.read_permit(ctx, effect).await?;
        let stopped =
            prior.is_some() && self.adapter.verify_suspended_runtime(source).await.is_ok();
        let plan = unpublished_suspend(prior, stopped);
        if matches!(plan, UnpublishedSuspend::Stopped) {
            return Ok(());
        }
        let provider = self.adapter.runtime_recovery().ok_or(PhaseBError::Fatal)?;
        let verification = NonexecutingRecoveryVerification {
            source: source.clone(),
            provider_plan: recovery.proof.provider_plan.clone(),
            provider_plan_sha256: recovery.proof.provider_plan_sha256.clone(),
        };
        let retry_refusal = |error| effect_error(adapter_failure(&error), true);
        // Refused read-only evidence must not reserve a stale controller RV.
        provider
            .verify_nonexecuting_recovery(&verification)
            .await
            .map_err(retry_refusal)?;
        let permit = if let UnpublishedSuspend::Refresh(prior) = plan {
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
            let confirmed = self
                .store
                .refresh_image_update_suspend_permit(ctx, effect, &prior, &proposed)
                .await
                .map_err(store_error)?;
            confirmed_image_write(confirmed).ok_or(PhaseBError::CustodyLost)?
        } else {
            self.reserve_permit(ctx, source, effect).await?
        };
        let current = self
            .store
            .read_image_update_unlaunched_source(ctx)
            .await
            .map_err(store_error)?;
        let observed = current.as_ref().map(|(current, _, _)| UnpublishedSource {
            recovery: current.lifecycle.unpublished_recovery.as_deref() == Some(recovery),
            home: current.lifecycle.home == sandbox.lifecycle.home,
            suspended: current.lifecycle.suspended_runtime == sandbox.lifecycle.suspended_runtime,
            running: current.runtime.is_some(),
        });
        let held = permit.pin();
        if !matches!(
            unpublished_continuation(observed, held, UnpublishedPermit::Pending),
            UnpublishedStep::ReadPermit
        ) {
            return Err(PhaseBError::CustodyLost);
        }
        let current = self.read_permit(ctx, effect).await?;
        let read = match current.as_ref() {
            Some(stored) => UnpublishedPermit::Observed(stored.pin()),
            None => UnpublishedPermit::Missing,
        };
        if !matches!(
            unpublished_continuation(observed, held, read),
            UnpublishedStep::Suspend
        ) {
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

fn confirmed_permit(
    permit: Confirmed<Option<ImageUpdatePermit>>,
) -> Result<Option<ImageUpdatePermit>, PhaseBError> {
    confirmed_image_permit(permit).map_err(|()| PhaseBError::CustodyLost)
}

// formal: no decision — Preserve the Runner decision in the worker's time units.
fn effect_error(error: ImageEffectFailure, unpublished: bool) -> PhaseBError {
    match image_effect_failure(error, unpublished) {
        ImageEffectDecision::CustodyLost => PhaseBError::CustodyLost,
        ImageEffectDecision::RetryAfterSeconds(seconds) => {
            PhaseBError::RetryAfter(Duration::from_secs(seconds))
        }
        ImageEffectDecision::Fatal => PhaseBError::Fatal,
    }
}

// formal: no decision — Use the exact stored variant with the original Image disposition.
fn store_error(error: SandboxStoreError) -> PhaseBError {
    effect_error(image_failure_origin(store_failure_origin(&error)), false)
}

// formal: no decision — Project each original Store variant to the corresponding ImageFailureOrigin tag.
pub(super) fn store_failure_origin(error: &SandboxStoreError) -> ImageFailureOrigin {
    match error {
        SandboxStoreError::AccountDeletionInProgress => ImageFailureOrigin::StoreAccountDeletionInProgress,
        SandboxStoreError::CreditRestricted => ImageFailureOrigin::StoreCreditRestricted,
        SandboxStoreError::Budget(_) => ImageFailureOrigin::StoreBudget,
        SandboxStoreError::AdmissionPaused => ImageFailureOrigin::StoreAdmissionPaused,
        SandboxStoreError::SessionCapacityUnavailable => ImageFailureOrigin::StoreSessionCapacityUnavailable,
        SandboxStoreError::TransactionCleanupCapacityExhausted => ImageFailureOrigin::StoreTransactionCleanupCapacityExhausted,
        SandboxStoreError::NotFound => ImageFailureOrigin::StoreNotFound,
        SandboxStoreError::Duplicate => ImageFailureOrigin::StoreDuplicate,
        SandboxStoreError::Conflict => ImageFailureOrigin::StoreConflict,
        SandboxStoreError::AuthorityEnded => ImageFailureOrigin::StoreAuthorityEnded,
        SandboxStoreError::CheckpointInProgress => ImageFailureOrigin::StoreCheckpointInProgress,
        SandboxStoreError::LifecycleBusy { .. } => ImageFailureOrigin::StoreLifecycleBusy,
        SandboxStoreError::SequenceConflict => ImageFailureOrigin::StoreSequenceConflict,
        SandboxStoreError::CaptureAdvanced => ImageFailureOrigin::StoreCaptureAdvanced,
        SandboxStoreError::CommandOutputMismatch => ImageFailureOrigin::StoreCommandOutputMismatch,
        SandboxStoreError::AgentLogCapacityExceeded => ImageFailureOrigin::StoreAgentLogCapacityExceeded,
        SandboxStoreError::LimitReached { .. } => ImageFailureOrigin::StoreLimitReached,
        SandboxStoreError::GlobalCapacityReached => ImageFailureOrigin::StoreGlobalCapacityReached,
        SandboxStoreError::SandboxNotReady => ImageFailureOrigin::StoreSandboxNotReady,
        SandboxStoreError::RetainedRuntimeUnverified => ImageFailureOrigin::StoreRetainedRuntimeUnverified,
        SandboxStoreError::WorkspaceRemovalSandboxPaused => ImageFailureOrigin::StoreWorkspaceRemovalSandboxPaused,
        SandboxStoreError::WorkspaceNameConflict => ImageFailureOrigin::StoreWorkspaceNameConflict,
        SandboxStoreError::WorkspaceLimitReached { .. } => ImageFailureOrigin::StoreWorkspaceLimitReached,
        SandboxStoreError::WorkspaceHasLiveAgents => ImageFailureOrigin::StoreWorkspaceHasLiveAgents,
        SandboxStoreError::WorkspaceOriginConflict => ImageFailureOrigin::StoreWorkspaceOriginConflict,
        SandboxStoreError::WorkspaceRecoveryConflict => ImageFailureOrigin::StoreWorkspaceRecoveryConflict,
        SandboxStoreError::SandboxOriginConflict => ImageFailureOrigin::StoreSandboxOriginConflict,
        SandboxStoreError::WorkspaceNotReady => ImageFailureOrigin::StoreWorkspaceNotReady,
        SandboxStoreError::AgentLimitReached { .. } => ImageFailureOrigin::StoreAgentLimitReached,
        SandboxStoreError::FirstMessageAttributionInvalid => ImageFailureOrigin::StoreFirstMessageAttributionInvalid,
        SandboxStoreError::AgentCreationConflict => ImageFailureOrigin::StoreAgentCreationConflict,
        SandboxStoreError::InvalidPage => ImageFailureOrigin::StoreInvalidPage,
        SandboxStoreError::InvalidTransaction(_) => ImageFailureOrigin::StoreInvalidTransaction,
        SandboxStoreError::Unavailable(_) => ImageFailureOrigin::StoreUnavailable,
        SandboxStoreError::AgentMessageUpdateUnpublished(_) => ImageFailureOrigin::StoreAgentMessageUpdateUnpublished,
        SandboxStoreError::Corrupt(_) => ImageFailureOrigin::StoreCorrupt,
    }
}

// formal: no decision — Pass the exact provider tag to cma_operation_runner::fenced_timeout::image_update_rules::image_failure_origin.
fn adapter_failure(error: &AdapterError) -> ImageEffectFailure {
    image_failure_origin(adapter_failure_origin(error))
}

// formal: no decision — Preserve every variant for the ordinary and recovery dispositions.
pub(super) fn adapter_failure_origin(error: &AdapterError) -> ImageFailureOrigin {
    match error {
        AdapterError::PromptNotWritten(_) => ImageFailureOrigin::AdapterPromptNotWritten,
        AdapterError::InputAuthorityUnavailable(_) => ImageFailureOrigin::AdapterInputAuthorityUnavailable,
        AdapterError::Unavailable(_) => ImageFailureOrigin::AdapterUnavailable,
        AdapterError::DesktopStarting => ImageFailureOrigin::AdapterDesktopStarting,
        AdapterError::DesktopFailed => ImageFailureOrigin::AdapterDesktopFailed,
        AdapterError::NativeClaimNotReady(_) => ImageFailureOrigin::AdapterNativeClaimNotReady,
        AdapterError::Rejected(_) => ImageFailureOrigin::AdapterRejected,
        AdapterError::InitializeWorkspaceDiscarded(_) => ImageFailureOrigin::AdapterInitializeWorkspaceDiscarded,
        AdapterError::AdmittedSandboxSpecDrift => ImageFailureOrigin::AdapterAdmittedSandboxSpecDrift,
        AdapterError::NativePoolConfigurationDrift => ImageFailureOrigin::AdapterNativePoolConfigurationDrift,
        AdapterError::NativePoolBindingUidMismatch => ImageFailureOrigin::AdapterNativePoolBindingUidMismatch,
        AdapterError::NativePoolTargetWatermarkDrift => ImageFailureOrigin::AdapterNativePoolTargetWatermarkDrift,
        AdapterError::NativePoolTargetSuperseded => ImageFailureOrigin::AdapterNativePoolTargetSuperseded,
        AdapterError::NativePoolDrainUnrecordedClaim => ImageFailureOrigin::AdapterNativePoolDrainUnrecordedClaim,
        AdapterError::NativePoolDrainAttachedMember => ImageFailureOrigin::AdapterNativePoolDrainAttachedMember,
        AdapterError::NativePoolDefinitionAbsent { .. } => ImageFailureOrigin::AdapterNativePoolDefinitionAbsent,
        AdapterError::AccessRevoked => ImageFailureOrigin::AdapterAccessRevoked,
        AdapterError::StaleFence { .. } => ImageFailureOrigin::AdapterStaleFence,
        AdapterError::SkillUpgradeRefused(_) => ImageFailureOrigin::AdapterSkillUpgradeRefused,
        AdapterError::OperationIdentityConflict(_) => ImageFailureOrigin::AdapterOperationIdentityConflict,
        AdapterError::RuntimeLedgerHold(_) => ImageFailureOrigin::AdapterRuntimeLedgerHold,
        AdapterError::RuntimeStartupHold(_) => ImageFailureOrigin::AdapterRuntimeStartupHold,
        AdapterError::AtCapacity(_) => ImageFailureOrigin::AdapterAtCapacity,
        AdapterError::TransactionCleanupCapacityExhausted => ImageFailureOrigin::AdapterTransactionCleanupCapacityExhausted,
        AdapterError::RuntimeCapacity(_) => ImageFailureOrigin::AdapterRuntimeCapacity,
        AdapterError::Unsupported(_) => ImageFailureOrigin::AdapterUnsupported,
        AdapterError::RuntimeContractMismatch(_) => ImageFailureOrigin::AdapterRuntimeContractMismatch,
        AdapterError::RuntimeTargetStartupExited(_) => ImageFailureOrigin::AdapterRuntimeTargetStartupExited,
    }
}

// formal: no decision — Apply cma_operation_runner::fenced_timeout::image_update_rules::{image_failure_origin, image_effect_failure} to the ordinary provider reply.
pub(super) fn classify_adapter_error(error: &AdapterError) -> PhaseBError {
    effect_error(adapter_failure(error), false)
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
