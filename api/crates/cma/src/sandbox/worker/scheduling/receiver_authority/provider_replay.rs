use std::future::Future;

use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_provider_replay, image_provider_replay_scope, ImageProviderReplayLeg,
    ImageProviderReplayRead, ImageProviderReplayStep,
};
use cma_operation_runner::receiver::{
    cold_rollback_step, provider_replay_read, ColdRollbackEvidence, ColdRollbackRead,
    ProviderReplayRead,
};
use cma_operation_runner::receiver_claim_rules::{replayed_permit, ReplayedTransition};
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

impl ProviderReplay {
    // formal: core — Borrow the recorded runtime transition with its permit. | Recorded replay | One to one. Another replay names no transition. | cma_operation_runner::receiver_claim_rules::replayed_permit
    fn transition(&self) -> Option<(ReplayedTransition, &RuntimeTransitionPermit)> {
        match self {
            Self::Pause(permit) => Some((ReplayedTransition::Suspend, permit)),
            Self::Revive(permit) => Some((ReplayedTransition::Resume, permit)),
            Self::ColdAllocation | Self::CreateRollback | Self::ImageUpdate(..) => None,
        }
    }
}

// formal: blocked — Carry out the selected durable provider read under the admitted claim. | Async Store | Decided by cma_operation_runner::receiver::provider_replay_read and cma_operation_runner::receiver::cold_rollback_step. | sandbox::worker::scheduling::receiver_authority::provider_replay::cold_rollback_reads_stop_at_the_first_evidence_or_store_error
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
        ProviderReplayRead::ImageUpdate { .. } => read_image_update_replay(store, claim).await,
        ProviderReplayRead::NoReplay => Ok(None),
    }
}

// formal: blocked — Await only the source that the last answer names. | Async Store | Decided by cma_operation_runner::receiver::cold_rollback_step. | sandbox::worker::scheduling::receiver_authority::provider_replay::cold_rollback_reads_stop_at_the_first_evidence_or_store_error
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

// formal: no decision — Name the Suspend transition after the placement check. | Task-local receiver scope | Decided by cma_operation_runner::receiver_claim_rules::replayed_permit.
pub(in crate::sandbox) fn pause_suspend_replay_permit(
    claim: &OperationContext,
) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
    let permit = scoped_replay(claim, |replay| {
        replayed_permit(replay.transition(), ReplayedTransition::Suspend).cloned()
    });
    #[cfg(test)]
    super::tests::observe_replay(super::tests::ReplayEvent::SuspendRead);
    permit
}

// formal: no decision — Name the Resume transition after the placement check. | Task-local receiver scope | Decided by cma_operation_runner::receiver_claim_rules::replayed_permit.
pub(in crate::sandbox) fn revive_resume_replay_permit(
    claim: &OperationContext,
) -> Result<Option<RuntimeTransitionPermit>, PhaseBError> {
    let permit = scoped_replay(claim, |replay| {
        replayed_permit(replay.transition(), ReplayedTransition::Resume).cloned()
    });
    #[cfg(test)]
    super::tests::observe_replay(super::tests::ReplayEvent::ResumeRead);
    permit
}

// formal: core — Name the recorded effect of an image update after the placement check. | Task-local receiver scope | Another replay names no effect. | cma_operation_runner::fenced_timeout::image_provider_rules::image_provider_replay_scope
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

// formal: no decision — Read the scoped replay after the placement check and hand it to the caller. The first error passes through unchanged, and a missing scope is lost custody.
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
fn a_recorded_transition_is_replayed_only_for_its_own_request() {
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction};
    use ReplayedTransition::{Resume, Suspend};

    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle::new("fixture-runtime"),
        generation: 3,
        controller_uid: "fixture-controller".into(),
        resource_version: "fixture-version".into(),
        operation_id: "fixture-operation".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let selected = |replay: &ProviderReplay, wanted| {
        replayed_permit(replay.transition(), wanted).map(|permit| permit.operation_id.clone())
    };
    let exact = Some(permit.operation_id.clone());
    let pause = ProviderReplay::Pause(permit.clone());
    let revive = ProviderReplay::Revive(permit);
    assert_eq!(selected(&pause, Suspend), exact);
    assert_eq!(selected(&pause, Resume), None);
    assert_eq!(selected(&revive, Resume), exact);
    assert_eq!(selected(&revive, Suspend), None);
    assert_eq!(selected(&ProviderReplay::CreateRollback, Resume), None);
}
