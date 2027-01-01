use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::RuntimeTransitionPermit;

use super::{require_sandbox_provider_placement, RECEIVER_SCOPE};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::store::outbox_debts::pre_upgrade_cleanup;
use crate::store::{ImageUpdateEffect, ImageUpdatePermit, MongoSandboxStore, IMAGE_UPDATE_READS};

#[derive(Clone)]
pub(super) enum ProviderReplay {
    ColdAllocation,
    CreateRollback,
    Pause(RuntimeTransitionPermit),
    Revive(RuntimeTransitionPermit),
    ImageUpdate(ImageUpdateEffect, ImageUpdatePermit),
}

pub(super) async fn read_provider_replay(
    store: &MongoSandboxStore,
    claim: &OperationContext,
) -> Result<Option<ProviderReplay>, SandboxStoreError> {
    match claim.lease.op_kind {
        MajorOpKind::ProvisionSandbox if claim.lease.phase == OpExecPhase::FencingRollback => {
            let has_rollback = store.core().has_journaled_cold_allocation(claim).await?
                || store
                    .read_detached_v2_create_rollback(claim)
                    .await?
                    .is_some()
                || store
                    .core()
                    .read_v2_claim_guard_for_rollback(claim, pre_upgrade_cleanup)
                    .await?
                    .is_some();
            Ok(has_rollback.then_some(ProviderReplay::CreateRollback))
        }
        // A prepared Create's Phase R fences its original Claim at the
        // provider; the runtime that missed its deadline cannot be required
        // to answer an owner challenge first.
        MajorOpKind::ClaimPreparedSandbox if claim.lease.phase == OpExecPhase::FencingRollback => {
            Ok(store
                .read_prepared_rollback(claim)
                .await?
                .map(|_| ProviderReplay::CreateRollback))
        }
        MajorOpKind::ProvisionSandbox => Ok(store
            .core()
            .confirm_recorded_cold_allocation(claim)
            .await?
            .then_some(ProviderReplay::ColdAllocation)),
        MajorOpKind::PauseSandbox => Ok(store
            .read_pause_suspend_replay(claim)
            .await?
            .map(ProviderReplay::Pause)),
        MajorOpKind::ReviveSandbox => Ok(store
            .read_revive_resume_replay(claim)
            .await?
            .map(ProviderReplay::Revive)),
        MajorOpKind::UpdateSandboxImage => read_image_update_replay(store, claim).await,
        _ => Ok(None),
    }
}

async fn read_image_update_replay(
    store: &MongoSandboxStore,
    claim: &OperationContext,
) -> Result<Option<ProviderReplay>, SandboxStoreError> {
    let target = ImageUpdateEffect::StartTarget;
    if claim.lease.phase == OpExecPhase::Executing {
        return Ok(accepted_image_permit(
            target,
            store
                .core()
                .image_update_permit(IMAGE_UPDATE_READS, claim, target, None)
                .await?,
        ));
    }

    let anchor = ImageUpdateEffect::StartAnchor;
    if store
        .core()
        .read_anchored_image_rollback(IMAGE_UPDATE_READS, claim)
        .await?
        .is_some()
    {
        let permit = store
            .core()
            .image_update_launch_permit_for_rollback(IMAGE_UPDATE_READS, claim, anchor)
            .await?;
        if let Some(replay) = accepted_image_permit(anchor, permit) {
            return Ok(Some(replay));
        }
    }
    Ok(accepted_image_permit(
        target,
        store
            .core()
            .image_update_launch_permit_for_rollback(IMAGE_UPDATE_READS, claim, target)
            .await?,
    ))
}

fn accepted_image_permit(
    effect: ImageUpdateEffect,
    permit: Confirmed<Option<ImageUpdatePermit>>,
) -> Option<ProviderReplay> {
    match permit {
        Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
            Some(ProviderReplay::ImageUpdate(effect, permit))
        }
        _ => None,
    }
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
