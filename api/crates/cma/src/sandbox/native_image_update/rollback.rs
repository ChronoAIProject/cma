use std::future::Future;
use std::time::Duration;

use cma_operation_runner::fenced_timeout::{
    image_provider_rules::{
        image_launch_permit, image_physical_stop, image_rollback_authority, image_stopped_identity,
        image_stopped_read, ImageStoppedIdentity, ImageStoppedRead, ImageStoppedStep,
    },
    image_update::{
        park_image_anchor, stop_before_anchor, AnchorParkPort, StoppedSource, TargetStopPort,
    },
    image_update_rules::{
        anchor_after_attempt, anchor_budget_ms, anchor_park_source, image_leg, AnchorNext,
        AnchorPark, ImageLeg,
    },
};

use super::{
    adapter_error, confirmed_permit, store_error, ImageUpdateBoot, ImageUpdateRollbackReceipt,
    NativeImageUpdate,
};
use crate::sandbox::runtime_attachment::recovery_runtime_request;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceAuthority, QuiescenceEvidence,
    QuiescenceProof, QuiescenceTarget,
};
use crate::sandbox::worker::lifecycle::reopen_owned::ReopenAttempt;
use crate::store::{ImageUpdateEffect, ImageUpdatePermit, ImageUpdateTargetFinality};
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::{
    RetainedStartupPolicyControl, RetainedStartupPolicyPredecessor, RetainedStartupPolicyUpgrade,
    RuntimeAdoptionRequest, RuntimeTransitionPermit,
};

struct FailedTarget<'a> {
    update: &'a NativeImageUpdate,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
    original: &'a RuntimeAdoptionRequest,
    target: &'a RuntimeAdoptionRequest,
}

impl TargetStopPort for FailedTarget<'_> {
    type Permit = RuntimeTransitionPermit;
    type ObservationError = layer3_adapter::AdapterError;
    type Error = PhaseBError;

    // formal: no decision — Close the admitted target launch using its original source.
    async fn close_target_launch(&self) -> Result<Option<Self::Permit>, Self::Error> {
        self.update
            .close_launch(self.ctx, self.original, ImageUpdateEffect::StartTarget)
            .await
    }

    // formal: no decision — Read physical stop for the admitted original.
    async fn verify_original_stopped(&self) -> Result<(), Self::ObservationError> {
        self.update
            .adapter
            .verify_suspended_runtime(self.original)
            .await
    }

    // formal: no decision — Use the target stop role with the admitted successor.
    async fn stop_target(&self) -> Result<(), Self::Error> {
        self.update
            .ensure_suspended(self.ctx, self.target, ImageUpdateEffect::SuspendTarget)
            .await
    }

    // formal: no decision — Use the rollback source stop role with the admitted original.
    async fn stop_original(&self) -> Result<(), Self::Error> {
        self.update
            .suspend_original(
                self.ctx,
                self.sandbox,
                self.original,
                ImageUpdateEffect::SuspendRollbackSource,
            )
            .await
    }
}

struct AnchorParkAttempt<'a, Read> {
    update: &'a NativeImageUpdate,
    ctx: &'a OperationContext,
    source: &'a RuntimeAdoptionRequest,
    anchor: &'a RuntimeAdoptionRequest,
    original_image: &'a str,
    policy: &'a dyn RetainedStartupPolicyControl,
    read: Read,
}

impl<Read, Reply> AnchorParkPort for AnchorParkAttempt<'_, Read>
where
    Read: Fn() -> Reply + Sync,
    Reply: Future<Output = Result<bool, PhaseBError>> + Send,
{
    type Predecessor = RetainedStartupPolicyPredecessor;
    type Error = PhaseBError;

    // formal: no decision — Inspect the stopped source through the retained provider policy.
    async fn inspect_source(&self) -> Result<Self::Predecessor, Self::Error> {
        self.policy
            .inspect_retained_startup_policy(self.source)
            .await
            .map_err(adapter_error)
    }

    // formal: no decision — Read the held reservation after the stopped source observation.
    fn reservation_retained(&self) -> Reply {
        (self.read)()
    }

    // formal: no decision — Check placement for this operation.
    fn require_placement(&self) -> Result<(), Self::Error> {
        crate::sandbox::worker::require_sandbox_provider_placement(self.ctx)
    }

    // formal: no decision — Apply the pinned provider policy using the observed predecessor.
    async fn park_source(&self, predecessor: Self::Predecessor) -> Result<(), Self::Error> {
        let key = self
            .ctx
            .keys()
            .supervisor_operation_key("update.park_original");
        self.policy
            .park_retained_runtime_policy(
                self.source,
                &RetainedStartupPolicyUpgrade {
                    operation_id: key.as_str(),
                    predecessor: &predecessor,
                    target_image: self.original_image,
                    successor_generation: self.anchor.generation,
                    journal_recovery: predecessor.journal_recovery,
                },
            )
            .await
            .map_err(adapter_error)
    }

    // formal: no decision — Check physical stop at the admitted anchor.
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
    // formal: blocked — Read provider finality and reread the original unlaunched admission. | MongoDB, native Home identity and provider status | Observe only the chosen predecessor, preserve the parked fallback and return the original observation after the exact admission reread. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::expired_rollback_anchor_without_permit_parks_the_stopped_target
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
        let source_plan =
            image_stopped_read::<RetainedStartupPolicyPredecessor>(ImageStoppedRead::Admission {
                phase: ctx.lease.phase,
                rollback_generation: rollback
                    .as_ref()
                    .map(|leg| leg.target_finality.suspended_generation),
                target_generation: target.generation,
            });
        if matches!(source_plan, ImageStoppedStep::Done(None)) {
            return Ok(None);
        }
        let original = recovery_runtime_request(sandbox, &target.original, &self.deployment)
            .map_err(adapter_error)?;
        let source = match source_plan {
            ImageStoppedStep::ReadTarget => {
                image_runtime(&original, &target.target_image, target.generation)
            }
            ImageStoppedStep::ReadOriginal => original.clone(),
            _ => return Ok(None),
        };
        let Some(policy) = self.adapter.retained_startup_policy() else {
            return Ok(None);
        };
        let qualify = |request: &RuntimeAdoptionRequest,
                       observed: &RetainedStartupPolicyPredecessor| {
            let home = request.spec.home_volume.as_ref();
            let uid = home
                .and_then(|home| home.receipt.native_authority.as_ref())
                .map(|authority| authority.sandbox_uid.as_str());
            let identity = uid
                .filter(|uid| *uid == observed.uid.as_str())
                .and_then(|_| home.and_then(|home| home.identity().ok()));
            image_stopped_identity(
                uid,
                identity.as_deref(),
                request.generation,
                request.expected_image.as_deref(),
                &ImageStoppedIdentity {
                    uid: &observed.uid,
                    home: &observed.home_identity,
                    generation: observed.generation,
                    image: &observed.image,
                    version: &observed.resource_version,
                },
            )
        };
        let stopped = policy
            .inspect_retained_startup_policy(&source)
            .await
            .ok()
            .filter(|observed| qualify(&source, observed));
        let mut step = image_stopped_read(ImageStoppedRead::Source {
            observed: stopped,
            rollback: rollback.is_some(),
        });
        loop {
            step = match step {
                ImageStoppedStep::ReadParked => {
                    let Some(leg) = rollback else {
                        return Ok(None);
                    };
                    let parked =
                        image_runtime(&original, &target.original.runtime_version, leg.generation);
                    let observed = policy
                        .inspect_retained_startup_policy(&parked)
                        .await
                        .ok()
                        .filter(|observed| qualify(&parked, observed));
                    image_stopped_read(ImageStoppedRead::Parked(observed))
                }
                ImageStoppedStep::ReadAdmission(observed) => {
                    let current = self
                        .store
                        .read_image_update_unlaunched_source(ctx)
                        .await
                        .map_err(store_error)?;
                    image_stopped_read(ImageStoppedRead::Retained {
                        observed,
                        admission_matches: current.as_ref() == Some(&admission),
                    })
                }
                ImageStoppedStep::Done(stopped) => return Ok(stopped),
                _ => return Ok(None),
            };
        }
    }

    // formal: blocked — Close the launch before checking physical stop and use the retained anchor reservation. | MongoDB, Tokio timeout and Runtime provider ports | Read anchor time, stop or park the exact provider, and reread the held reservation between inspection and park. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::image_update_refuses_park_after_the_held_reservation_changes
    pub(super) async fn recover(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, ImageUpdateRollbackReceipt)>, PhaseBError> {
        if !matches!(
            image_leg(ctx.lease.op_kind, ctx.lease.phase),
            Some(ImageLeg::Anchor)
        ) {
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
                let stopped = stop_before_anchor(&FailedTarget {
                    update: self,
                    ctx,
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
                        rollback_proof(&receipt.context, &leg.target_finality)?,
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
        let closed_launch = self
            .close_launch(ctx, source, ImageUpdateEffect::StartAnchor)
            .await?;
        let anchor = image_runtime(&original, &target.original.runtime_version, leg.generation);
        let suspended = if image_physical_stop(self.adapter.verify_suspended_runtime(&anchor).await)
        {
            // The anchor may have stopped or the previous park may already have applied.
            suspended_anchor(target.original, leg.generation)
        } else {
            let observed = self
                .adapter
                .verify_suspended_runtime(source)
                .await
                .map_err(adapter_error);
            match anchor_park_source(
                observed,
                target.original.provision_generation,
                source.generation,
                closed_launch,
            ) {
                AnchorPark::KeepOriginal => target.original,
                AnchorPark::ParkSource => {
                    let policy = self
                        .adapter
                        .retained_startup_policy()
                        .ok_or(PhaseBError::Fatal)?;
                    let parked = park_image_anchor(&AnchorParkAttempt {
                        update: self,
                        ctx,
                        source,
                        anchor: &anchor,
                        original_image: &target.original.runtime_version,
                        policy,
                        read: || async {
                            let current = self
                                .store
                                .read_anchored_image_rollback(ctx)
                                .await
                                .map_err(store_error)?;
                            Ok(leg.matches_reservation(current.as_ref()))
                        },
                    })
                    .await?;
                    if !parked {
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

    // formal: blocked — Confirm the exact replay and fence the original launch before returning its permit. | Scoped receiver and Runtime provider fence | Compare the complete original permit and fence its actual transition when present. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::runtime_update_rollback_refreshes_target_suspend_after_takeover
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
        let replay = crate::sandbox::worker::image_update_replay_permit(ctx, effect)?;
        if !image_launch_permit(
            permit.as_ref().map(ImageUpdatePermit::pin),
            replay.as_ref().map(ImageUpdatePermit::pin),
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

    // formal: blocked — Positive physical stop skips another Suspend. | Runtime provider observation and Suspend | Observe the requested source first and Suspend only when confirmation fails. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::expired_rollback_anchor_without_permit_parks_the_stopped_target
    async fn ensure_suspended(
        &self,
        ctx: &OperationContext,
        source: &RuntimeAdoptionRequest,
        effect: ImageUpdateEffect,
    ) -> Result<(), PhaseBError> {
        if image_physical_stop(self.adapter.verify_suspended_runtime(source).await) {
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
// formal: blocked — Bind physical finality to the original allocation, operation and fence. | Runner authority and quiescence rules | Open the allocation proof using the exact retained finality and current custody after the Runner authority check. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::runtime_update_rollback_refreshes_target_suspend_after_takeover
fn rollback_proof(
    ctx: &OperationContext,
    finality: &ImageUpdateTargetFinality,
) -> Result<QuiescenceProof, PhaseBError> {
    if !image_rollback_authority(
        matches!(ctx.quiescence_target, QuiescenceTarget::Allocation { .. }),
        &ctx.lease.op_id,
        ctx.lease.originating_fence(),
        ctx.runtime_generation,
        &finality.operation_id,
        finality.origin_fence,
        finality.target_generation,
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
