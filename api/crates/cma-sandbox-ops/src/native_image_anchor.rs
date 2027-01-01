//! Reopen or suspend the reserved anchor of a native image rollback.

use std::{future::Future, time::Duration};

use cma_operation_runner::fenced_timeout::{
    image_update::StoppedSource,
    image_update_rules::{
        anchor_after_attempt, anchor_budget_ms, anchor_park_source, AnchorNext, AnchorPark,
    },
    Confirmed, OperationContext, PhaseBError,
};
use layer2_core::sandbox::{store::SandboxStoreError, RuntimeBinding, Sandbox};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeTransitionPermit, SandboxAdapter,
};

use crate::native_image_boot::{image_launch_permit_view, ImageBootPermit};
use crate::runtime_attachment::recovery_runtime_request;
use crate::worker::lifecycle::{
    image_stopped_source::{image_runtime_request, StoppedImageTarget},
    image_update_admission::{
        image_anchor_reservation, image_launch_permit_current, image_rollback_quiescence,
        image_rollback_stopped_source, image_rollback_target,
        image_suspend_replay_confirmed, image_update_confirmed, image_update_leg_admitted,
        AnchorReservation, ImageLaunchPermitRead, ImageStoppedSource, ImageUpdateConfirmation,
        ImageUpdateLeg,
    },
    image_update_refusal::{
        image_update_phase_refusal, image_update_provider_error, image_update_store_error,
    },
};

type AnchorError = PhaseBError<Duration, tokio::time::Instant>;

pub struct ImageAnchor<'a> {
    pub original: &'a RuntimeAdoptionRequest,
    pub source: &'a RuntimeAdoptionRequest,
    pub binding: &'a RuntimeBinding,
    pub generation: u64,
    pub deadline_ms: i64,
}

pub enum ImageAnchorResult<Receipt> {
    Reopened(Receipt),
    Paused(RuntimeBinding),
}

pub struct ImageAnchorEffects<Clock, Reopen, Close, Verify, Park, Suspend> {
    pub clock: Clock,
    pub reopen: Reopen,
    pub close: Close,
    pub verify: Verify,
    pub park: Park,
    pub suspend: Suspend,
}

pub struct AdmittedImageRollback<Target> {
    pub sandbox: Sandbox,
    pub target: Target,
    pub original: RuntimeAdoptionRequest,
    pub successor: RuntimeAdoptionRequest,
}

// formal: blocked — Read and render the original target only under the admitted rollback lease, then require the Sandbox's retained quiescence. | Store future and Sandbox::require_unpublished_runtime_quiescence | image_update_leg_admitted, image_rollback_target, recovery_request_generation, image_rollback_quiescence | native_image_anchor::rollback_admission_checks_the_lease_before_reading_the_target
pub async fn admit_image_rollback<Target>(
    context: &OperationContext,
    deployment: &str,
    read_target: impl Future<Output = Result<Option<(Sandbox, Target)>, SandboxStoreError>>,
    target_view: fn(&Target) -> StoppedImageTarget<'_>,
) -> Result<AdmittedImageRollback<Target>, AnchorError> {
    if !image_update_leg_admitted(
        context.lease.op_kind,
        context.lease.phase,
        ImageUpdateLeg::Rollback,
    ) {
        return Err(PhaseBError::CustodyLost);
    }
    let (sandbox, target) =
        image_rollback_target(read_target.await.map_err(image_update_store_error)?)
            .map_err(image_update_phase_refusal)?;
    let admitted = target_view(&target);
    let original = recovery_runtime_request(&sandbox, admitted.original, deployment)
        .map_err(|error| image_update_provider_error(&error))?;
    image_rollback_quiescence(sandbox.require_unpublished_runtime_quiescence())
        .map_err(image_update_phase_refusal)?;
    let successor = image_runtime_request(&original, admitted.image, admitted.generation);
    Ok(AdmittedImageRollback {
        sandbox,
        target,
        original,
        successor,
    })
}

// formal: core — Carry the original Store confirmation and its exact value through the image update rule. | worker::lifecycle::image_update_admission::image_update_confirmed
pub fn confirmed_image_update_value<T>(confirmation: Confirmed<T>) -> Option<T> {
    image_update_confirmed(match confirmation {
        Confirmed::Applied(value) => ImageUpdateConfirmation::Applied(value),
        Confirmed::Replayed(value) => ImageUpdateConfirmation::Replayed(value),
        Confirmed::StaleFence => ImageUpdateConfirmation::StaleFence,
        Confirmed::Superseded => ImageUpdateConfirmation::Superseded,
    })
}

// formal: blocked — Await the original reservation read and use the Runner's actual stopped-source receipt for the missing leg. | Store and provider futures | image_anchor_reservation, image_rollback_stopped_source, image_update_confirmed | native_image_anchor::anchor_reservation_uses_only_the_confirmed_stopped_source
pub async fn reserve_image_anchor<'a, Leg, Reserve>(
    original: &'a RuntimeAdoptionRequest,
    successor: &'a RuntimeAdoptionRequest,
    read: impl Future<Output = Result<Option<Leg>, SandboxStoreError>>,
    stop: impl Future<Output = Result<StoppedSource<RuntimeTransitionPermit>, AnchorError>>,
    reserve: impl FnOnce(&'a RuntimeAdoptionRequest, Option<RuntimeTransitionPermit>) -> Reserve,
) -> Result<Option<Leg>, AnchorError>
where
    Reserve: Future<Output = Result<Confirmed<Leg>, AnchorError>>,
{
    let reservation = image_anchor_reservation(read.await.map_err(image_update_store_error)?);
    if let AnchorReservation::Existing(leg) = reservation {
        return Ok(Some(leg));
    }
    let observed = match stop.await? {
        StoppedSource::Original { closed_launch } => ImageStoppedSource::Original(closed_launch),
        StoppedSource::Target { closed_launch } => ImageStoppedSource::Target(closed_launch),
    };
    let (source, closed_launch) = image_rollback_stopped_source(observed, original, successor);
    reserve(source, closed_launch)
        .await
        .map(confirmed_image_update_value)
}

// formal: blocked — Fence the exact stored launch under the original scoped replay and placement. | Store permit and provider futures | image_launch_permit_current | native_image_boot::rollback_closes_only_the_retained_launch_permit
pub async fn close_image_launch<Permit>(
    source: &RuntimeAdoptionRequest,
    adapter: &dyn SandboxAdapter,
    held: impl Future<Output = Result<Option<Permit>, AnchorError>>,
    replay: impl FnOnce() -> Result<Option<Permit>, AnchorError>,
    view: fn(&Permit) -> ImageBootPermit<'_>,
    placement: impl FnOnce() -> Result<(), AnchorError>,
) -> Result<Option<RuntimeTransitionPermit>, AnchorError> {
    let held = held.await?;
    let admitted = held.as_ref().map(view);
    if !image_launch_permit_current(
        admitted.map(image_launch_permit_view),
        ImageLaunchPermitRead::Replay(
            replay()?
                .as_ref()
                .map(|permit| image_launch_permit_view(view(permit))),
        ),
    ) {
        return Err(PhaseBError::CustodyLost);
    }
    let Some(permit) = admitted else {
        return Ok(None);
    };
    placement()?;
    let transition = permit.transition;
    adapter
        .fence_runtime_transition(source, transition)
        .await
        .map_err(|error| image_update_provider_error(&error))?;
    Ok(Some(transition.clone()))
}

// formal: blocked — Observe the exact reserved anchor under its deadline, then retain its reopen receipt or complete provider suspension. | Store clock, Tokio timeout and provider futures | anchor_budget_ms, anchor_after_attempt, image_suspend_replay_confirmed, anchor_park_source | native_image_anchor::anchor_reopen_and_stop_keep_the_original_call_order
pub async fn recover_image_anchor<Receipt, Clock, Reopen, Close, Verify, Park, Suspend>(
    anchor: ImageAnchor<'_>,
    effects: ImageAnchorEffects<
        impl Fn() -> Clock,
        impl FnOnce() -> Reopen,
        impl FnOnce() -> Close,
        impl Fn(RuntimeAdoptionRequest) -> Verify,
        impl FnOnce(RuntimeAdoptionRequest) -> Park,
        impl FnOnce(RuntimeAdoptionRequest) -> Suspend,
    >,
) -> Result<Option<ImageAnchorResult<Receipt>>, AnchorError>
where
    Clock: Future<Output = Result<i64, SandboxStoreError>>,
    Reopen: Future<Output = Result<Receipt, AnchorError>>,
    Close: Future<Output = Result<Option<RuntimeTransitionPermit>, AnchorError>>,
    Verify: Future<Output = Result<(), AdapterError>>,
    Park: Future<Output = Result<bool, AnchorError>>,
    Suspend: Future<Output = Result<(), AnchorError>>,
{
    let ImageAnchorEffects {
        clock,
        reopen,
        close,
        verify,
        park,
        suspend,
    } = effects;
    if let Some(remaining) = anchor_remaining_time(anchor.deadline_ms, clock()).await? {
        let attempt = tokio::time::timeout(remaining, async { reopen().await }).await;
        match anchor_after_attempt(attempt.ok()) {
            AnchorNext::PublishReopen(receipt) => {
                return Ok(Some(ImageAnchorResult::Reopened(receipt)))
            }
            AnchorNext::Yield => return Ok(None),
            AnchorNext::RetainedRuntimeUnverified => {
                return Err(PhaseBError::RetainedRuntimeUnverified)
            }
            AnchorNext::ReadServerTime => {
                if anchor_remaining_time(anchor.deadline_ms, clock())
                    .await?
                    .is_some()
                {
                    return Ok(None);
                }
            }
        }
    }

    let closed = close().await?;
    let request = image_runtime_request(
        anchor.original,
        &anchor.binding.runtime_version,
        anchor.generation,
    );
    if image_suspend_replay_confirmed(Some(verify(request.clone()).await)) {
        return Ok(Some(ImageAnchorResult::Paused(suspended_binding(
            anchor.binding,
            anchor.generation,
        ))));
    }
    let source_stop = verify(anchor.source.clone())
        .await
        .map_err(|error| image_update_provider_error(&error));
    match anchor_park_source(
        source_stop,
        anchor.binding.provision_generation,
        anchor.source.generation,
        closed,
    ) {
        AnchorPark::KeepOriginal => {
            return Ok(Some(ImageAnchorResult::Paused(anchor.binding.clone())))
        }
        AnchorPark::ParkSource => {
            if !park(request).await? {
                return Ok(None);
            }
        }
        AnchorPark::SuspendAnchor => suspend(request).await?,
        AnchorPark::Refuse(error) => return Err(error),
    }
    Ok(Some(ImageAnchorResult::Paused(suspended_binding(
        anchor.binding,
        anchor.generation,
    ))))
}

// formal: blocked — Verify the original runtime and fall back to its admitted suspension only when verification fails. | SandboxAdapter and provider Futures | image_suspend_replay_confirmed | native_image_anchor::suspension_fallback_runs_only_after_failed_verification
pub async fn ensure_image_suspended(
    verify: impl Future<Output = Result<(), AdapterError>>,
    suspend: impl Future<Output = Result<(), AnchorError>>,
) -> Result<(), AnchorError> {
    if image_suspend_replay_confirmed(Some(verify.await)) {
        return Ok(());
    }
    suspend.await
}

// formal: core — Convert the proved exact positive clock interval into a Duration. | anchor_budget_ms
async fn anchor_remaining_time(
    deadline_ms: i64,
    clock: impl Future<Output = Result<i64, SandboxStoreError>>,
) -> Result<Option<Duration>, AnchorError> {
    clock
        .await
        .map(|now| anchor_budget_ms(deadline_ms, now).map(Duration::from_millis))
        .map_err(image_update_store_error)
}

// formal: no decision — Copy the original binding with the observed stopped anchor generation and no boot.
fn suspended_binding(original: &RuntimeBinding, generation: u64) -> RuntimeBinding {
    RuntimeBinding {
        provision_generation: Some(generation),
        boot_id: None,
        ..original.clone()
    }
}
