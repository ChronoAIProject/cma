use cma_sandbox_ops::worker::receiver_provider_replay::{
    self, cold_rollback_evidence, read_image_replay,
};
use cma_sandbox_ops::worker::receiver_replay_access::{
    image_replay_permit, pause_replay_permit, revive_replay_permit,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::RuntimeTransitionPermit;

use super::{require_sandbox_provider_placement, RECEIVER_SCOPE};
use crate::sandbox::worker::fenced_timeout::{OperationContext, PhaseBError};
use crate::store::{ImageUpdateEffect, ImageUpdatePermit, MongoSandboxStore};

pub(super) type ProviderReplay =
    receiver_provider_replay::ProviderReplay<RuntimeTransitionPermit, ImageUpdatePermit>;

// formal: blocked — Supply the original durable reads for each admitted replay route. | MongoSandboxStore | receiver_provider_replay::read_provider_replay | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::image_update_replays_exact_launch_before_or_after_provider_application
pub(super) async fn read_provider_replay(
    store: &MongoSandboxStore,
    claim: &OperationContext,
) -> Result<Option<ProviderReplay>, SandboxStoreError> {
    receiver_provider_replay::read_provider_replay(
        (claim.lease.op_kind, claim.lease.phase),
        cold_rollback_evidence(
            store.has_journaled_cold_allocation(claim),
            async {
                Ok(store
                    .read_detached_v2_create_rollback(claim)
                    .await?
                    .is_some())
            },
            async {
                Ok(store
                    .read_v2_claim_guard_for_rollback(claim)
                    .await?
                    .is_some())
            },
        ),
        async { Ok(store.read_prepared_rollback(claim).await?.is_some()) },
        store.confirm_recorded_cold_allocation(claim),
        store.read_pause_suspend_replay(claim),
        store.read_revive_resume_replay(claim),
        |rollback| {
            read_image_replay(
                rollback,
                store.image_update_permit(claim, ImageUpdateEffect::StartTarget, None),
                async { Ok(store.read_anchored_image_rollback(claim).await?.is_some()) },
                store
                    .image_update_launch_permit_for_rollback(claim, ImageUpdateEffect::StartAnchor),
                store
                    .image_update_launch_permit_for_rollback(claim, ImageUpdateEffect::StartTarget),
            )
        },
    )
    .await
}

// formal: blocked — Read the current placed scope before selecting its exact Suspend permit. | task-local receiver placement | pause_replay_permit | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::quiescence_recovery_tests::quiescence_takeover_fences_stale_park_and_replays_lost_suspend_receipt
pub(in crate::sandbox) fn pause_suspend_replay_permit(
    claim: &OperationContext,
) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
    scoped_replay(claim, |replay| pause_replay_permit(replay).cloned())
}

// formal: blocked — Read the current placed scope before selecting its exact Resume permit. | task-local receiver placement | revive_replay_permit | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::b3_late_batch_c_loses_to_same_fence_rollback
pub(in crate::sandbox) fn revive_resume_replay_permit(
    claim: &OperationContext,
) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
    scoped_replay(claim, |replay| revive_replay_permit(replay).cloned())
}

// formal: blocked — Read the current placed scope and compare the exact typed image effect before returning a permit. | task-local receiver placement and Core Store image effect | image_replay_permit | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::image_update_replays_exact_launch_before_or_after_provider_application
pub(in crate::sandbox) fn image_update_replay_permit(
    claim: &OperationContext,
    effect: ImageUpdateEffect,
) -> Result<Option<ImageUpdatePermit>, PhaseBError> {
    scoped_replay(claim, |replay| image_replay_permit(replay, effect).cloned())
}

// formal: blocked — Require current placement before accessing the existing task-local replay value. | DispatchRouting and Tokio task-local scope | require_sandbox_provider_placement | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::b3_late_batch_c_loses_to_same_fence_rollback
fn scoped_replay<T>(
    claim: &OperationContext,
    select: impl FnOnce(&ProviderReplay) -> Option<T>,
) -> Result<Option<T>, PhaseBError> {
    require_sandbox_provider_placement(claim)?;
    RECEIVER_SCOPE
        .try_with(|scope| scope.provider_replay.as_ref().and_then(select))
        .map_err(|_| PhaseBError::CustodyLost)
}
