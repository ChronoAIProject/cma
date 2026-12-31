//! Reopen or suspend the reserved anchor of a native image rollback.

use std::{future::Future, time::Duration};

use cma_operation_runner::fenced_timeout::{
    image_update_rules::{
        anchor_after_attempt, anchor_budget_ms, anchor_park_source, AnchorNext, AnchorPark,
    },
    PhaseBError,
};
use layer2_core::sandbox::{store::SandboxStoreError, RuntimeBinding};
use layer3_adapter::{AdapterError, RuntimeAdoptionRequest, RuntimeTransitionPermit};

use crate::worker::lifecycle::{
    image_stopped_source::image_runtime_request,
    image_update_admission::image_suspend_replay_confirmed,
    image_update_refusal::{image_update_provider_error, image_update_store_error},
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
