use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_provider_replay, image_provider_replay_scope, ImageProviderReplayLeg,
    ImageProviderReplayRead, ImageProviderReplayStep,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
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

pub(super) async fn read_provider_replay(
    store: &MongoSandboxStore,
    claim: &OperationContext,
) -> Result<Option<ProviderReplay>, SandboxStoreError> {
    match claim.lease.op_kind {
        MajorOpKind::ProvisionSandbox if claim.lease.phase == OpExecPhase::FencingRollback => {
            let has_rollback = store.has_journaled_cold_allocation(claim).await?
                || store
                    .read_detached_v2_create_rollback(claim)
                    .await?
                    .is_some()
                || store
                    .read_v2_claim_guard_for_rollback(claim)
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

// formal: blocked — Execute the checked replay plan against the original read-only Store ports. | MongoDB | Poll the exact executing or rollback reads and return their errors unchanged. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_takeover_replays_the_anchor_without_replacing_the_original_pin
async fn read_image_update_replay(
    store: &MongoSandboxStore,
    claim: &OperationContext,
) -> Result<Option<ProviderReplay>, SandboxStoreError> {
    use ImageProviderReplayRead as Read;
    use ImageProviderReplayStep as Step;

    let mut step = image_provider_replay(Read::Start(claim.lease.phase));
    loop {
        step = match step {
            Step::ReadExecutingTarget => image_provider_replay(Read::TargetPermit(
                store
                    .image_update_permit(claim, ImageUpdateEffect::StartTarget, None)
                    .await?,
            )),
            Step::ReadAnchorReservation => image_provider_replay(Read::AnchorReservation {
                present: store.read_anchored_image_rollback(claim).await?.is_some(),
            }),
            Step::ReadAnchorPermit => image_provider_replay(Read::AnchorPermit(
                store
                    .image_update_launch_permit_for_rollback(claim, ImageUpdateEffect::StartAnchor)
                    .await?,
            )),
            Step::ReadRollbackTarget => image_provider_replay(Read::TargetPermit(
                store
                    .image_update_launch_permit_for_rollback(claim, ImageUpdateEffect::StartTarget)
                    .await?,
            )),
            Step::Done(replay) => {
                return Ok(replay.map(|(leg, permit)| {
                    let effect = match leg {
                        ImageProviderReplayLeg::Target => ImageUpdateEffect::StartTarget,
                        ImageProviderReplayLeg::Anchor => ImageUpdateEffect::StartAnchor,
                    };
                    ProviderReplay::ImageUpdate(effect, permit)
                }))
            }
        };
    }
}

pub(in crate::sandbox) fn pause_suspend_replay_permit(
    claim: &OperationContext,
) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
    let permit = scoped_replay(claim, |replay| match replay {
        ProviderReplay::Pause(permit) => Some(permit.clone()),
        _ => None,
    });
    #[cfg(test)]
    super::tests::observe_replay(super::tests::ReplayEvent::SuspendRead);
    permit
}

pub(in crate::sandbox) fn revive_resume_replay_permit(
    claim: &OperationContext,
) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
    let permit = scoped_replay(claim, |replay| match replay {
        ProviderReplay::Revive(permit) => Some(permit.clone()),
        _ => None,
    });
    #[cfg(test)]
    super::tests::observe_replay(super::tests::ReplayEvent::ResumeRead);
    permit
}

// formal: blocked — Select the original permit by its exact effect key after checking provider placement. | Tokio task-local receiver scope and Runner comparison | The scoped receiver checks placement, then the Runner rule tests the exact retained effect key. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::image_update_replays_exact_launch_before_or_after_provider_application
pub(in crate::sandbox) fn image_update_replay_permit(
    claim: &OperationContext,
    effect: ImageUpdateEffect,
) -> Result<Option<ImageUpdatePermit>, PhaseBError> {
    scoped_replay(claim, |replay| {
        let observed = match replay {
            ProviderReplay::ImageUpdate(kind, permit) => Some((kind.key(), permit)),
            _ => None,
        };
        image_provider_replay_scope(observed, effect.key()).cloned()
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
