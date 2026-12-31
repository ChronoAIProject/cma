use cma_operation_runner::receiver::{provider_replay_read, ProviderReplayRead};
use cma_sandbox_ops::worker::receiver_provider_replay::{
    cold_rollback_evidence, read_image_replay,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::RuntimeTransitionPermit;

use super::{require_sandbox_provider_placement, RECEIVER_SCOPE};
use crate::sandbox::worker::fenced_timeout::{OperationContext, PhaseBError};
use crate::store::{ImageUpdateEffect, ImageUpdatePermit, MongoSandboxStore};

#[derive(Clone)]
pub(super) enum ProviderReplay {
    ColdAllocation,
    CreateRollback,
    Pause(RuntimeTransitionPermit),
    Revive(RuntimeTransitionPermit),
    ImageUpdate(ImageUpdateEffect, ImageUpdatePermit),
}

// formal: core — Execute the selected durable provider read under the admitted claim. | receiver::provider_replay_read
pub(super) async fn read_provider_replay(
    store: &MongoSandboxStore,
    claim: &OperationContext,
) -> Result<Option<ProviderReplay>, SandboxStoreError> {
    match provider_replay_read(claim.lease.op_kind, claim.lease.phase) {
        ProviderReplayRead::ColdRollback => {
            let has_rollback = cold_rollback_evidence(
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
            )
            .await?;
            Ok(has_rollback.then_some(ProviderReplay::CreateRollback))
        }
        // A prepared Create's Phase R fences its original Claim at the
        // provider; the runtime that missed its deadline cannot be required
        // to answer an owner challenge first.
        ProviderReplayRead::PreparedRollback => Ok(store
            .read_prepared_rollback(claim)
            .await?
            .map(|_| ProviderReplay::CreateRollback)),
        ProviderReplayRead::ColdAllocation => Ok(store
            .confirm_recorded_cold_allocation(claim)
            .await?
            .then_some(ProviderReplay::ColdAllocation)),
        ProviderReplayRead::Pause => Ok(store
            .read_pause_suspend_replay(claim)
            .await?
            .map(ProviderReplay::Pause)),
        ProviderReplayRead::Revive => Ok(store
            .read_revive_resume_replay(claim)
            .await?
            .map(ProviderReplay::Revive)),
        ProviderReplayRead::ImageUpdate { rollback } => {
            read_image_update_replay(store, claim, rollback).await
        }
        ProviderReplayRead::NoReplay => Ok(None),
    }
}

// formal: blocked — Supply the original target, anchor and rollback Store reads to the replay driver. | MongoSandboxStore | read_image_replay | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::runtime_update_rollback_refreshes_target_suspend_after_takeover
async fn read_image_update_replay(
    store: &MongoSandboxStore,
    claim: &OperationContext,
    rollback: bool,
) -> Result<Option<ProviderReplay>, SandboxStoreError> {
    let observed = read_image_replay(
        rollback,
        store.image_update_permit(claim, ImageUpdateEffect::StartTarget, None),
        async { Ok(store.read_anchored_image_rollback(claim).await?.is_some()) },
        store.image_update_launch_permit_for_rollback(claim, ImageUpdateEffect::StartAnchor),
        store.image_update_launch_permit_for_rollback(claim, ImageUpdateEffect::StartTarget),
    )
    .await?;
    Ok(observed.map(|(effect, permit)| ProviderReplay::ImageUpdate(effect, permit)))
}

pub(in crate::sandbox) fn pause_suspend_replay_permit(
    claim: &OperationContext,
) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
    scoped_replay(claim, |replay| match replay {
        ProviderReplay::Pause(permit) => Some(permit.clone()),
        _ => None,
    })
}

pub(in crate::sandbox) fn revive_resume_replay_permit(
    claim: &OperationContext,
) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
    scoped_replay(claim, |replay| match replay {
        ProviderReplay::Revive(permit) => Some(permit.clone()),
        _ => None,
    })
}

pub(in crate::sandbox) fn image_update_replay_permit(
    claim: &OperationContext,
    effect: ImageUpdateEffect,
) -> Result<Option<ImageUpdatePermit>, PhaseBError> {
    scoped_replay(claim, |replay| match replay {
        ProviderReplay::ImageUpdate(kind, permit) if kind.key() == effect.key() => {
            Some(permit.clone())
        }
        _ => None,
    })
}

fn scoped_replay<T>(
    claim: &OperationContext,
    select: impl FnOnce(&ProviderReplay) -> Option<T>,
) -> Result<Option<T>, PhaseBError> {
    require_sandbox_provider_placement(claim)?;
    RECEIVER_SCOPE
        .try_with(|scope| scope.provider_replay.as_ref().and_then(select))
        .map_err(|_| PhaseBError::CustodyLost)
}
