//! Select the original Store evidence for receiver provider replay.

use std::future::Future;

use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_operation_runner::{
    fenced_timeout::Confirmed,
    receiver::{
        cold_rollback_step, image_rollback_read, provider_permit_replay, provider_replay_read,
        ColdRollbackEvidence, ColdRollbackRead, ImageRollbackRead, ProviderPermit,
        ProviderReplayRead, RollbackAnchor,
    },
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_provider_replay_spec.rs");

// formal: blocked — Poll the rollback journal, detached Claim and retained Claim guard in the exact selected order. | Store futures | cold_rollback_step | receiver_provider_replay::cold_rollback_reads_stop_at_the_first_evidence_or_store_error
pub async fn cold_rollback_evidence<E>(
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

// formal: blocked — Read only the executing permit or the selected order of rollback permits. | Store futures | image_rollback_read, accepted_image_permit | receiver_provider_replay::image_replay_keeps_anchor_and_target_reads_in_order
pub async fn read_image_replay<Permit, Error>(
    rollback: bool,
    forward: impl Future<Output = Result<Confirmed<Option<Permit>>, Error>>,
    anchor_present: impl Future<Output = Result<bool, Error>>,
    anchor_permit: impl Future<Output = Result<Confirmed<Option<Permit>>, Error>>,
    target: impl Future<Output = Result<Confirmed<Option<Permit>>, Error>>,
) -> Result<Option<(ImageUpdateEffect, Permit)>, Error> {
    if !rollback {
        return Ok(accepted_image_permit(
            ImageUpdateEffect::StartTarget,
            forward.await?,
        ));
    }

    let anchor = if anchor_present.await? {
        RollbackAnchor::AwaitingPermit
    } else {
        RollbackAnchor::Missing
    };
    let anchor_plan = image_rollback_read::<(ImageUpdateEffect, Permit)>(anchor);
    if matches!(anchor_plan, ImageRollbackRead::ReadAnchorPermit) {
        let checked = RollbackAnchor::Observed(accepted_image_permit(
            ImageUpdateEffect::StartAnchor,
            anchor_permit.await?,
        ));
        if let ImageRollbackRead::ReplayAnchor(replay) = image_rollback_read(checked) {
            return Ok(Some(replay));
        }
    }
    Ok(accepted_image_permit(
        ImageUpdateEffect::StartTarget,
        target.await?,
    ))
}

// Rule — Preserve the selected image effect and its exact permit after a confirmed apply or replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accepted_image_permit_rule(effect, permit, result)))]
pub fn accepted_image_permit<Permit>(
    effect: ImageUpdateEffect,
    permit: Confirmed<Option<Permit>>,
) -> Option<(ImageUpdateEffect, Permit)> {
    let observed = match permit {
        Confirmed::Applied(permit) => ProviderPermit::Applied(permit),
        Confirmed::Replayed(permit) => ProviderPermit::Replayed(permit),
        Confirmed::StaleFence => ProviderPermit::StaleFence,
        Confirmed::Superseded => ProviderPermit::Superseded,
    };
    provider_permit_replay(effect, observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub enum ProviderReplay<Transition, Image> {
    ColdAllocation,
    CreateRollback,
    Pause(Transition),
    Revive(Transition),
    ImageUpdate(ImageUpdateEffect, Image),
}

// formal: blocked — Poll only the durable replay source selected for the original operation kind and phase. | Store futures | provider_replay_read | receiver_provider_replay::provider_replay_polls_only_the_admitted_source
pub async fn read_provider_replay<Transition, Image, Error, ImageRead>(
    operation: (MajorOpKind, OpExecPhase),
    cold_rollback: impl Future<Output = Result<bool, Error>>,
    prepared_rollback: impl Future<Output = Result<bool, Error>>,
    cold_allocation: impl Future<Output = Result<bool, Error>>,
    pause: impl Future<Output = Result<Option<Transition>, Error>>,
    revive: impl Future<Output = Result<Option<Transition>, Error>>,
    image: impl FnOnce(bool) -> ImageRead,
) -> Result<Option<ProviderReplay<Transition, Image>>, Error>
where
    ImageRead: Future<Output = Result<Option<(ImageUpdateEffect, Image)>, Error>>,
{
    use ProviderReplayRead::*;
    Ok(match provider_replay_read(operation.0, operation.1) {
        ColdRollback => cold_rollback
            .await?
            .then_some(ProviderReplay::CreateRollback),
        PreparedRollback => prepared_rollback
            .await?
            .then_some(ProviderReplay::CreateRollback),
        ColdAllocation => cold_allocation
            .await?
            .then_some(ProviderReplay::ColdAllocation),
        Pause => pause.await?.map(ProviderReplay::Pause),
        Revive => revive.await?.map(ProviderReplay::Revive),
        ImageUpdate { rollback } => image(rollback)
            .await?
            .map(|(effect, permit)| ProviderReplay::ImageUpdate(effect, permit)),
        NoReplay => None,
    })
}
