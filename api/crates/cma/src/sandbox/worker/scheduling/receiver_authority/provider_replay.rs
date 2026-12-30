use std::future::Future;

use cma_operation_runner::receiver::{
    cold_rollback_step, image_rollback_read, provider_permit_replay, provider_replay_read,
    ColdRollbackEvidence, ColdRollbackRead, ImageRollbackRead, ProviderPermit, ProviderReplayRead,
    RollbackAnchor,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::RuntimeTransitionPermit;

use super::{require_sandbox_provider_placement, RECEIVER_SCOPE};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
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

// formal: core — Await only the source named by the preceding evidence decision. | receiver::cold_rollback_step
async fn cold_rollback_evidence<E>(
    journal: impl Future<Output = Result<bool, E>>,
    detached: impl Future<Output = Result<bool, E>>,
    guard: impl Future<Output = Result<bool, E>>,
) -> Result<bool, E> {
    use ColdRollbackEvidence::{Absent, Confirmed, Failed, Read};
    use ColdRollbackRead::{AllocationJournal, DetachedClaim, RetainedClaimGuard};

    let plan = cold_rollback_step(AllocationJournal, journal.await);
    let plan = match plan {
        Read(DetachedClaim) => cold_rollback_step(DetachedClaim, detached.await),
        terminal => terminal,
    };
    let plan = match plan {
        Read(RetainedClaimGuard) => cold_rollback_step(RetainedClaimGuard, guard.await),
        terminal => terminal,
    };
    match plan {
        Confirmed => Ok(true),
        Absent => Ok(false),
        Failed(error) => Err(error),
        Read(_) => unreachable!("the retained Claim guard completes the rollback reads"),
    }
}

// formal: core — Read the rollback anchor and carry out the selected launch permit reads. | receiver::image_rollback_read
async fn read_image_update_replay(
    store: &MongoSandboxStore,
    claim: &OperationContext,
    rollback: bool,
) -> Result<Option<ProviderReplay>, SandboxStoreError> {
    let target = ImageUpdateEffect::StartTarget;
    if !rollback {
        return Ok(accepted_image_permit(
            target,
            store.image_update_permit(claim, target, None).await?,
        ));
    }

    let anchor = if store.read_anchored_image_rollback(claim).await?.is_some() {
        RollbackAnchor::AwaitingPermit
    } else {
        RollbackAnchor::Missing
    };
    let anchor_plan = image_rollback_read::<ProviderReplay>(anchor);
    if matches!(anchor_plan, ImageRollbackRead::ReadAnchorPermit) {
        let effect = ImageUpdateEffect::StartAnchor;
        let permit = store
            .image_update_launch_permit_for_rollback(claim, effect)
            .await?;
        let checked = RollbackAnchor::Observed(accepted_image_permit(effect, permit));
        if let ImageRollbackRead::ReplayAnchor(replay) = image_rollback_read(checked) {
            return Ok(Some(replay));
        }
    }
    Ok(accepted_image_permit(
        target,
        store
            .image_update_launch_permit_for_rollback(claim, target)
            .await?,
    ))
}

// formal: core — Translate the store outcome and return its selected effect and original permit. | receiver::provider_permit_replay
fn accepted_image_permit(
    effect: ImageUpdateEffect,
    permit: Confirmed<Option<ImageUpdatePermit>>,
) -> Option<ProviderReplay> {
    let observed = match permit {
        Confirmed::Applied(permit) => ProviderPermit::Applied(permit),
        Confirmed::Replayed(permit) => ProviderPermit::Replayed(permit),
        Confirmed::StaleFence => ProviderPermit::StaleFence,
        Confirmed::Superseded => ProviderPermit::Superseded,
    };
    provider_permit_replay(effect, observed)
        .map(|(effect, permit)| ProviderReplay::ImageUpdate(effect, permit))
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

#[cfg(test)]
#[tokio::test]
async fn cold_rollback_reads_stop_at_the_first_evidence_or_store_error() {
    use std::cell::RefCell;

    for (answers, expected, reads) in [
        ([Ok(true), Ok(true), Ok(true)], Ok(true), &["journal"][..]),
        (
            [Ok(false), Ok(true), Ok(true)],
            Ok(true),
            &["journal", "detached"],
        ),
        (
            [Ok(false), Ok(false), Ok(true)],
            Ok(true),
            &["journal", "detached", "guard"],
        ),
        (
            [Ok(false), Ok(false), Ok(false)],
            Ok(false),
            &["journal", "detached", "guard"],
        ),
        (
            [Err("journal"), Ok(true), Ok(true)],
            Err("journal"),
            &["journal"],
        ),
        (
            [Ok(false), Err("detached"), Ok(true)],
            Err("detached"),
            &["journal", "detached"],
        ),
        (
            [Ok(false), Ok(false), Err("guard")],
            Err("guard"),
            &["journal", "detached", "guard"],
        ),
    ] {
        let observed = RefCell::new(Vec::new());
        let read = |source, answer| {
            let observed = &observed;
            async move {
                observed.borrow_mut().push(source);
                answer
            }
        };
        let result = cold_rollback_evidence(
            read("journal", answers[0]),
            read("detached", answers[1]),
            read("guard", answers[2]),
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(observed.into_inner().as_slice(), reads);
    }
}

#[cfg(test)]
#[test]
fn image_replay_keeps_the_selected_effect_and_exact_committed_permit() {
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction};

    let permit = ImageUpdatePermit {
        transition: RuntimeTransitionPermit {
            runtime: RuntimeHandle::new("fixture-runtime"),
            generation: 3,
            controller_uid: "fixture-controller".into(),
            resource_version: "fixture-version".into(),
            operation_id: "fixture-operation".into(),
            action: RuntimeTransitionAction::Resume,
        },
        predecessor: None,
    };
    for (effect, expected_key, observed) in [
        (
            ImageUpdateEffect::StartTarget,
            "update.start_target",
            Confirmed::Applied(Some(permit.clone())),
        ),
        (
            ImageUpdateEffect::StartAnchor,
            "update.start_anchor",
            Confirmed::Replayed(Some(permit.clone())),
        ),
    ] {
        let Some(ProviderReplay::ImageUpdate(effect, retained)) =
            accepted_image_permit(effect, observed)
        else {
            panic!("expected the committed launch permit");
        };
        assert_eq!(effect.key(), expected_key);
        assert_eq!(retained, permit);
    }
    for absent in [
        Confirmed::Applied(None),
        Confirmed::Replayed(None),
        Confirmed::StaleFence,
        Confirmed::Superseded,
    ] {
        assert!(accepted_image_permit(ImageUpdateEffect::StartAnchor, absent).is_none());
    }
}
