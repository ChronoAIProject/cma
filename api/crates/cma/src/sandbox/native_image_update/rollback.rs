use std::time::Duration;

use cma_operation_runner::fenced_timeout::image_update::{
    park_image_anchor, stop_before_anchor, AnchorParkPort, StoppedSource, TargetStopPort,
};

use cma_operation_runner::fenced_timeout::image_update_rules::{
    anchor_after_attempt, anchor_budget_ms, anchor_park_source, AnchorNext, AnchorPark,
};

use super::{
    adapter_error, confirmed_image_update_value, confirmed_permit, launch_permit_identity,
    store_error, ImageUpdateBoot, ImageUpdateRollbackReceipt, NativeImageUpdate,
};
use crate::sandbox::runtime_attachment::recovery_runtime_request;
use crate::sandbox::worker::fenced_timeout::{
    OperationContext, PhaseBError, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    QuiescenceTarget,
};
use crate::sandbox::worker::lifecycle::reopen_owned::ReopenAttempt;
use crate::store::{ImageUpdateEffect, ImageUpdateRollback, ImageUpdateTargetFinality};
use cma_sandbox_ops::worker::lifecycle::image_update_admission::{
    image_anchor_source, image_launch_permit_current, image_rollback_finality_current,
    image_unlaunched_source, image_update_leg_admitted, ImageLaunchPermitRead, ImageProbeBinding,
    ImageRollbackIdentity, ImageStoppedRollback, ImageUpdateLeg,
};
use cma_sandbox_ops::worker::lifecycle::revive_rules::{
    stopped_predecessor_matches, RetainedSource, StoppedPredecessor,
};
use layer2_core::sandbox::RuntimeBinding;
use layer3_adapter::{
    AdapterError, RetainedStartupPolicyControl, RetainedStartupPolicyPredecessor,
    RetainedStartupPolicyUpgrade, RuntimeAdoptionRequest, RuntimeTransitionPermit,
};

struct RollbackSourceEffects<'a> {
    update: &'a NativeImageUpdate,
    context: &'a OperationContext,
    sandbox: &'a layer2_core::sandbox::Sandbox,
    original: &'a RuntimeAdoptionRequest,
    target: &'a RuntimeAdoptionRequest,
}

impl TargetStopPort for RollbackSourceEffects<'_> {
    type Permit = RuntimeTransitionPermit;
    type ObservationError = AdapterError;
    type Error = PhaseBError;

    async fn close_target_launch(&self) -> Result<Option<Self::Permit>, Self::Error> {
        self.update
            .close_launch(self.context, self.original, ImageUpdateEffect::StartTarget)
            .await
    }

    async fn verify_original_stopped(&self) -> Result<(), Self::ObservationError> {
        self.update
            .adapter
            .verify_suspended_runtime(self.original)
            .await
    }

    async fn stop_target(&self) -> Result<(), Self::Error> {
        self.update
            .ensure_suspended(self.context, self.target, ImageUpdateEffect::SuspendTarget)
            .await
    }

    async fn stop_original(&self) -> Result<(), Self::Error> {
        self.update
            .suspend_original(
                self.context,
                self.sandbox,
                self.original,
                ImageUpdateEffect::SuspendRollbackSource,
            )
            .await
    }
}

/// Provider effects over the original rollback attempt and its retained reservation.
struct AnchorParkEffects<'a> {
    update: &'a NativeImageUpdate,
    context: &'a OperationContext,
    policy: &'a dyn RetainedStartupPolicyControl,
    source: &'a RuntimeAdoptionRequest,
    anchor: &'a RuntimeAdoptionRequest,
    image: &'a str,
    held: &'a ImageUpdateRollback,
}

impl AnchorParkPort for AnchorParkEffects<'_> {
    type Predecessor = RetainedStartupPolicyPredecessor;
    type Error = PhaseBError;

    async fn inspect_source(&self) -> Result<Self::Predecessor, Self::Error> {
        self.policy
            .inspect_retained_startup_policy(self.source)
            .await
            .map_err(adapter_error)
    }

    async fn reservation_retained(&self) -> Result<bool, Self::Error> {
        let observed = self
            .update
            .store
            .read_anchored_image_rollback(self.context)
            .await
            .map_err(store_error)?;
        Ok(self.held.matches_reservation(observed.as_ref()))
    }

    fn require_placement(&self) -> Result<(), Self::Error> {
        crate::sandbox::worker::require_sandbox_provider_placement(self.context)
    }

    async fn park_source(&self, predecessor: Self::Predecessor) -> Result<(), Self::Error> {
        let key = self
            .context
            .keys()
            .supervisor_operation_key("update.park_original");
        self.policy
            .park_retained_runtime_policy(
                self.source,
                &RetainedStartupPolicyUpgrade {
                    operation_id: key.as_str(),
                    predecessor: &predecessor,
                    target_image: self.image,
                    successor_generation: self.held.generation,
                    journal_recovery: predecessor.journal_recovery,
                },
            )
            .await
            .map_err(adapter_error)
    }

    async fn verify_anchor_stopped(&self) -> Result<(), Self::Error> {
        self.update
            .adapter
            .verify_suspended_runtime(self.anchor)
            .await
            .map_err(adapter_error)
    }
}

impl NativeImageUpdate {
    /// Prove a stopped native source while both the provider identity and the
    /// committed operation still exclude a prior launch for this leg.
    // formal: blocked — Read and reread store custody, with provider requests from image_unlaunched_source and evidence checked by stopped_predecessor_matches. | image_update_admission::unlaunched_source_requires_the_exact_stopped_generation
    pub(in crate::sandbox) async fn prove_stopped_without_image_update_launch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RetainedStartupPolicyPredecessor>, PhaseBError> {
        let Some(admission) = self
            .store
            .read_image_update_unlaunched_source(ctx)
            .await
            .map_err(store_error)?
        else {
            return Ok(None);
        };
        let (sandbox, target, rollback) = &admission;
        let Some(probe) = image_unlaunched_source(
            ctx.lease.phase,
            ImageProbeBinding {
                image: &target.target_image,
                generation: target.generation,
            },
            &target.original.runtime_version,
            rollback.as_ref().map(|leg| ImageStoppedRollback {
                suspended_generation: leg.target_finality.suspended_generation,
                parked_generation: leg.generation,
            }),
        ) else {
            return Ok(None);
        };
        let original = recovery_runtime_request(sandbox, &target.original, &self.deployment)
            .map_err(adapter_error)?;
        let source = probe.primary_override.map_or_else(
            || original.clone(),
            |binding| image_runtime(&original, binding.image, binding.generation),
        );
        let Some(policy) = self.adapter.retained_startup_policy() else {
            return Ok(None);
        };
        let qualify = |request: &RuntimeAdoptionRequest,
                       observed: &RetainedStartupPolicyPredecessor| {
            request.spec.home_volume.as_ref().is_some_and(|home| {
                home.receipt
                    .native_authority
                    .as_ref()
                    .is_some_and(|authority| {
                        let home_identity = home.identity().ok();
                        stopped_predecessor_matches(
                            RetainedSource {
                                uid: &authority.sandbox_uid,
                                home_identity: home_identity.as_deref(),
                                generation: request.generation,
                                image: request.expected_image.as_deref(),
                            },
                            StoppedPredecessor {
                                uid: &observed.uid,
                                home_identity: &observed.home_identity,
                                generation: observed.generation,
                                image: &observed.image,
                                resource_version: &observed.resource_version,
                            },
                        )
                    })
            })
        };
        let mut stopped = policy
            .inspect_retained_startup_policy(&source)
            .await
            .ok()
            .filter(|observed| qualify(&source, observed));
        if stopped.is_none() {
            if let Some(binding) = probe.parked_fallback {
                let parked = image_runtime(&original, binding.image, binding.generation);
                stopped = policy
                    .inspect_retained_startup_policy(&parked)
                    .await
                    .ok()
                    .filter(|observed| qualify(&parked, observed));
            }
        }
        if stopped.is_none()
            || self
                .store
                .read_image_update_unlaunched_source(ctx)
                .await
                .map_err(store_error)?
                .as_ref()
                != Some(&admission)
        {
            return Ok(None);
        }
        Ok(stopped)
    }

    pub(super) async fn recover(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, ImageUpdateRollbackReceipt)>, PhaseBError> {
        if !image_update_leg_admitted(ctx.lease.op_kind, ctx.lease.phase, ImageUpdateLeg::Rollback)
        {
            return Err(PhaseBError::CustodyLost);
        }
        let (sandbox, target) = self
            .store
            .read_image_update_target(ctx)
            .await
            .map_err(store_error)?
            .ok_or(PhaseBError::CustodyLost)?;
        let original = recovery_runtime_request(&sandbox, &target.original, &self.deployment)
            .map_err(adapter_error)?;
        sandbox
            .require_unpublished_runtime_quiescence()
            .map_err(|_| PhaseBError::RetryAfter(Duration::from_secs(1)))?;
        let successor = image_runtime(&original, &target.target_image, target.generation);
        let leg = match self
            .store
            .read_anchored_image_rollback(ctx)
            .await
            .map_err(store_error)?
        {
            Some(reserved) => reserved,
            None => {
                let stopped = stop_before_anchor(&RollbackSourceEffects {
                    update: self,
                    context: ctx,
                    sandbox: &sandbox,
                    original: &original,
                    target: &successor,
                })
                .await?;
                let (source, closed_launch) = match stopped {
                    StoppedSource::Original { closed_launch } => (&original, closed_launch),
                    StoppedSource::Target { closed_launch } => (&successor, Some(closed_launch)),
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
                let confirmation = self
                    .store
                    .reserve_anchored_image_rollback(ctx, &evidence, finality)
                    .await
                    .map_err(store_error)?;
                let Some(leg) = confirmed_image_update_value(confirmation) else {
                    return Ok(None);
                };
                leg
            }
        };
        let source = image_anchor_source(
            leg.target_finality.suspended_generation,
            (original.generation, &original),
            &successor,
        );
        if let Some(remaining) = self.remaining_rollback_time(leg.deadline_at_ms).await? {
            let reopened = tokio::time::timeout(remaining, async {
                let permit = self
                    .reserve_permit(ctx, source, ImageUpdateEffect::StartAnchor)
                    .await?;
                let (runtime, observed, context) = self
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
                    ImageUpdateBoot {
                        context,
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
            match anchor_after_attempt(reopened.ok()) {
                AnchorNext::PublishReopen(receipt) => {
                    return Ok(Some((
                        rollback_proof(receipt.context(), &leg.target_finality)?,
                        ImageUpdateRollbackReceipt::Reopened(Box::new(receipt)),
                    )));
                }
                AnchorNext::Yield => return Ok(None),
                AnchorNext::RetainedRuntimeUnverified => {
                    return Err(PhaseBError::RetainedRuntimeUnverified);
                }
                AnchorNext::ReadServerTime => {
                    if self
                        .remaining_rollback_time(leg.deadline_at_ms)
                        .await?
                        .is_some()
                    {
                        return Ok(None);
                    }
                }
            }
        }
        let closed_anchor = self
            .close_launch(ctx, source, ImageUpdateEffect::StartAnchor)
            .await?;
        let anchor = image_runtime(&original, &target.original.runtime_version, leg.generation);
        let suspended = if self.adapter.verify_suspended_runtime(&anchor).await.is_ok() {
            // The anchor may have stopped or the previous park may already have applied.
            suspended_anchor(target.original, leg.generation)
        } else {
            let source_stop = self
                .adapter
                .verify_suspended_runtime(source)
                .await
                .map_err(adapter_error);
            match anchor_park_source(
                source_stop,
                target.original.provision_generation,
                source.generation,
                closed_anchor,
            ) {
                AnchorPark::KeepOriginal => target.original,
                AnchorPark::ParkSource => {
                    let policy = self
                        .adapter
                        .retained_startup_policy()
                        .ok_or(PhaseBError::Fatal)?;
                    if !park_image_anchor(&AnchorParkEffects {
                        update: self,
                        context: ctx,
                        policy,
                        source,
                        anchor: &anchor,
                        image: &target.original.runtime_version,
                        held: &leg,
                    })
                    .await?
                    {
                        return Ok(None);
                    }
                    suspended_anchor(target.original, leg.generation)
                }
                AnchorPark::SuspendAnchor => {
                    self.ensure_suspended(ctx, &anchor, ImageUpdateEffect::SuspendAnchor)
                        .await?;
                    suspended_anchor(target.original, leg.generation)
                }
                AnchorPark::Refuse(error) => return Err(error),
            }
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
            .map(|now| anchor_budget_ms(deadline_ms, now).map(Duration::from_millis))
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
        if !image_launch_permit_current(
            permit.as_ref().map(launch_permit_identity),
            ImageLaunchPermitRead::Replay(
                crate::sandbox::worker::image_update_replay_permit(ctx, effect)?
                    .as_ref()
                    .map(launch_permit_identity),
            ),
        ) {
            return Err(PhaseBError::CustodyLost);
        }
        if let Some(permit) = &permit {
            crate::sandbox::worker::require_sandbox_provider_placement(ctx)?;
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

fn suspended_anchor(original: RuntimeBinding, generation: u64) -> RuntimeBinding {
    RuntimeBinding {
        provision_generation: Some(generation),
        boot_id: None,
        ..original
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
    if !image_rollback_finality_current(
        matches!(ctx.quiescence_target, QuiescenceTarget::Allocation { .. }),
        ImageRollbackIdentity {
            operation_id: &ctx.lease.op_id,
            origin_fence: ctx.lease.originating_fence(),
            target_generation: ctx.runtime_generation,
        },
        ImageRollbackIdentity {
            operation_id: &finality.operation_id,
            origin_fence: finality.origin_fence,
            target_generation: finality.target_generation,
        },
    ) {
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
