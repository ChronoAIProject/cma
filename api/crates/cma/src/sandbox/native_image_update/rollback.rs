use std::time::Duration;

use super::{
    adapter_error, confirmed_permit, store_error, ImageUpdateBoot, ImageUpdateRollbackReceipt,
    NativeImageUpdate,
};
use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceAuthority, QuiescenceEvidence,
    QuiescenceProof, QuiescenceTarget,
};
use crate::sandbox::worker::lifecycle::reopen_owned::ReopenAttempt;
use crate::store::{ImageUpdateEffect, ImageUpdateTargetFinality};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::RuntimeBinding;
use layer3_adapter::{RuntimeAdoptionRequest, RuntimeTransitionPermit};

impl NativeImageUpdate {
    pub(super) async fn recover(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, ImageUpdateRollbackReceipt)>, PhaseBError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || ctx.lease.phase != OpExecPhase::FencingRollback
        {
            return Err(PhaseBError::CustodyLost);
        }
        let (sandbox, target) = self
            .store
            .read_image_update_target(ctx)
            .await
            .map_err(store_error)?
            .ok_or(PhaseBError::CustodyLost)?;
        let original = retained_runtime_request(&sandbox, &target.original, &self.deployment)
            .map_err(adapter_error)?;
        let successor = image_runtime(&original, &target.target_image, target.generation);
        let leg = match self
            .store
            .read_anchored_image_rollback(ctx)
            .await
            .map_err(store_error)?
        {
            Some(reserved) => reserved,
            None => {
                let closed_launch = self
                    .close_launch(ctx, &original, ImageUpdateEffect::StartTarget)
                    .await?;
                let source = if self
                    .adapter
                    .verify_suspended_runtime(&original)
                    .await
                    .is_ok()
                {
                    &original
                } else if closed_launch.is_some() {
                    self.ensure_suspended(ctx, &successor, ImageUpdateEffect::SuspendTarget)
                        .await?;
                    &successor
                } else {
                    self.ensure_suspended(ctx, &original, ImageUpdateEffect::SuspendRollbackSource)
                        .await?;
                    &original
                };
                let finality = ImageUpdateTargetFinality {
                    operation_id: target.operation_id.clone(),
                    origin_fence: target.origin_fence,
                    runtime_id: source.handle.0.clone(),
                    target_generation: target.generation,
                    suspended_generation: source.generation,
                    closed_launch,
                };
                let evidence = rollback_proof(ctx, &finality)?;
                match self
                    .store
                    .reserve_anchored_image_rollback(ctx, &evidence, finality)
                    .await
                    .map_err(store_error)?
                {
                    Confirmed::Applied(leg) | Confirmed::Replayed(leg) => leg,
                    Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
                }
            }
        };
        let source = if leg.target_finality.suspended_generation == original.generation {
            &original
        } else {
            &successor
        };
        if let Some(remaining) = self.remaining_rollback_time(leg.deadline_at_ms).await? {
            let reopened = tokio::time::timeout(remaining, async {
                let permit = self
                    .reserve_permit(ctx, source, ImageUpdateEffect::StartAnchor)
                    .await?;
                let (runtime, observed) = self
                    .boot(
                        ctx,
                        &sandbox,
                        source,
                        &permit,
                        &target.original.runtime_version,
                        leg.generation,
                    )
                    .await?;
                self.reopen(
                    ctx,
                    ImageUpdateBoot {
                        sandbox: sandbox.clone(),
                        runtime,
                        observed,
                        image: target.original.runtime_version.clone(),
                    },
                    ReopenAttempt::UpdateRollback {
                        deadline_at_ms: leg.deadline_at_ms,
                    },
                )
                .await
            })
            .await;
            match reopened {
                Ok(Ok(receipt)) => {
                    return Ok(Some((
                        rollback_proof(ctx, &leg.target_finality)?,
                        ImageUpdateRollbackReceipt::Reopened(Box::new(receipt)),
                    )));
                }
                Ok(Err(PhaseBError::CustodyLost)) => return Ok(None),
                Ok(Err(PhaseBError::RetryAfter(_))) => {
                    if self
                        .remaining_rollback_time(leg.deadline_at_ms)
                        .await?
                        .is_some()
                    {
                        return Ok(None);
                    }
                }
                Ok(Err(PhaseBError::Fatal)) | Err(_) => (),
            }
        }
        let anchor_dispatched = self
            .close_launch(ctx, source, ImageUpdateEffect::StartAnchor)
            .await?;
        let suspended = if anchor_dispatched.is_some() {
            let anchor = image_runtime(&original, &target.original.runtime_version, leg.generation);
            if self
                .ensure_suspended(ctx, &anchor, ImageUpdateEffect::SuspendAnchor)
                .await
                .is_ok()
            {
                RuntimeBinding {
                    provision_generation: Some(leg.generation),
                    boot_id: None,
                    ..target.original
                }
            } else if self
                .adapter
                .verify_suspended_runtime(&original)
                .await
                .is_ok()
            {
                target.original
            } else {
                return Ok(None);
            }
        } else if self
            .adapter
            .verify_suspended_runtime(&original)
            .await
            .is_ok()
        {
            target.original
        } else {
            // The provider must retain the original image before a future
            // same-image Revive can use this suspended runtime.
            return Ok(None);
        };
        Ok(Some((
            rollback_proof(ctx, &leg.target_finality)?,
            ImageUpdateRollbackReceipt::Paused(suspended),
        )))
    }

    async fn remaining_rollback_time(
        &self,
        deadline_ms: i64,
    ) -> Result<Option<Duration>, PhaseBError> {
        self.store
            .sandbox_phases("rotating")
            .server_time_ms()
            .await
            .map(|now| {
                deadline_ms
                    .checked_sub(now)
                    .filter(|remaining| *remaining > 0)
                    .and_then(|remaining| u64::try_from(remaining).ok())
                    .map(Duration::from_millis)
            })
            .map_err(store_error)
    }

    async fn close_launch(
        &self,
        ctx: &OperationContext,
        source: &RuntimeAdoptionRequest,
        effect: ImageUpdateEffect,
    ) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
        let permit = self
            .store
            .image_update_launch_permit_for_rollback(ctx, effect)
            .await
            .map_err(store_error)
            .and_then(confirmed_permit)?;
        if let Some(permit) = &permit {
            self.adapter
                .fence_runtime_transition(source, &permit.transition)
                .await
                .map_err(adapter_error)?;
        }
        Ok(permit.map(|permit| permit.transition))
    }

    async fn ensure_suspended(
        &self,
        ctx: &OperationContext,
        source: &RuntimeAdoptionRequest,
        effect: ImageUpdateEffect,
    ) -> Result<(), PhaseBError> {
        if self.adapter.verify_suspended_runtime(source).await.is_ok() {
            return Ok(());
        }
        self.suspend(ctx, source, effect).await
    }
}

fn image_runtime(
    original: &RuntimeAdoptionRequest,
    image: &str,
    generation: u64,
) -> RuntimeAdoptionRequest {
    let mut request = original.clone();
    request.spec.runtime_image = Some(image.to_owned());
    request.generation = generation;
    request.with_expected_image(image)
}

/// Each rollback attempt combines the durable target closure with a fresh
/// observation of the anchor under the currently held operation lease.
fn rollback_proof(
    ctx: &OperationContext,
    finality: &ImageUpdateTargetFinality,
) -> Result<QuiescenceProof, PhaseBError> {
    if !matches!(ctx.quiescence_target, QuiescenceTarget::Allocation { .. })
        || finality.operation_id != ctx.lease.op_id
        || finality.origin_fence != ctx.lease.originating_fence()
        || finality.target_generation != ctx.runtime_generation
    {
        return Err(PhaseBError::CustodyLost);
    }
    QuiescenceProof::confirm(
        ctx,
        QuiescenceEvidence::Allocation {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().to_string(),
                runtime_generation: finality.target_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            target: ctx.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: 0,
        },
    )
    .ok_or(PhaseBError::Fatal)
}
