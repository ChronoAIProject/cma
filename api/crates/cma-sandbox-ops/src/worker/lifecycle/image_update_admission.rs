//! Admit the numbered image-update leg and classify its exact refusal.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

use crate::rules::{retained_binding_exact, RuntimeBindingEvidence};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_update_admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageUpdateLeg {
    Target,
    Rollback,
}

// Rule — The target runs only under the executing image-update lease. Rollback requires the same operation in its fencing phase.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures image_update_leg_admitted_rule(kind, phase, leg, admitted)))]
pub fn image_update_leg_admitted(
    kind: MajorOpKind,
    phase: OpExecPhase,
    leg: ImageUpdateLeg,
) -> bool {
    matches!(
        (kind, phase, leg),
        (
            MajorOpKind::UpdateSandboxImage,
            OpExecPhase::Executing,
            ImageUpdateLeg::Target
        ) | (
            MajorOpKind::UpdateSandboxImage,
            OpExecPhase::FencingRollback,
            ImageUpdateLeg::Rollback,
        )
    )
}

// Rule — Boot the target under an executing image update and the anchor under its fencing rollback. A different operation admits no image boot.
#[cfg_attr(verus_keep_ghost, verus_spec(leg => ensures image_boot_leg_rule(kind, phase, leg)))]
pub fn image_boot_leg(kind: MajorOpKind, phase: OpExecPhase) -> Option<ImageUpdateLeg> {
    if image_update_leg_admitted(kind, phase, ImageUpdateLeg::Target) {
        Some(ImageUpdateLeg::Target)
    } else if image_update_leg_admitted(kind, phase, ImageUpdateLeg::Rollback) {
        Some(ImageUpdateLeg::Rollback)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageUpdateFault {
    LostCustody,
    Unavailable,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageUpdateRefusal {
    CustodyLost,
    RetryAfterSeconds(u64),
    Fatal,
}

// Rule — Lost custody ends the attempt and unavailability retries after one second. Every other fault is fatal.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures image_update_refusal_rule(fault, refusal)))]
pub fn image_update_refusal(fault: ImageUpdateFault) -> ImageUpdateRefusal {
    match fault {
        ImageUpdateFault::LostCustody => ImageUpdateRefusal::CustodyLost,
        ImageUpdateFault::Unavailable => ImageUpdateRefusal::RetryAfterSeconds(1),
        ImageUpdateFault::Other => ImageUpdateRefusal::Fatal,
    }
}

// Rule — A stale provider fence ends custody. Every other refusal while stopping an unexecuted original retries after one second.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures nonexecuting_suspend_refusal_rule(stale_fence, refusal)))]
pub fn nonexecuting_suspend_refusal(stale_fence: bool) -> ImageUpdateRefusal {
    if stale_fence {
        ImageUpdateRefusal::CustodyLost
    } else {
        ImageUpdateRefusal::RetryAfterSeconds(1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSuspendReplayVerification {
    Skip,
    VerifyStopped,
}

// Rule — Verify a stopped runtime on replay exactly when its suspension permit was retained.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures image_suspend_replay_verification_rule(permit, route)))]
pub fn image_suspend_replay_verification<P>(permit: Option<&P>) -> ImageSuspendReplayVerification {
    match permit {
        Some(_) => ImageSuspendReplayVerification::VerifyStopped,
        None => ImageSuspendReplayVerification::Skip,
    }
}

// Rule — An image suspension can be replayed only after the provider confirms that the runtime is stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures image_suspend_replay_rule(observed, confirmed)))]
pub fn image_suspend_replay_confirmed<E>(observed: Option<Result<(), E>>) -> bool {
    match observed {
        Some(result) => result.is_ok(),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ImagePermitObservation<T, E> {
    Prepared(T),
    SpecDrift(E),
    Refused(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImagePermitPreparation<T, P> {
    Prepared(T, Option<P>),
    Replay(P),
}

// Rule — Only admitted Sandbox spec drift can reuse the exact retained permit after preparation fails.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_permit_preparation_rule(observed, prior, result)))]
pub fn image_permit_preparation<T, P, E>(
    observed: ImagePermitObservation<T, E>,
    prior: Option<P>,
) -> Result<ImagePermitPreparation<T, P>, E> {
    match observed {
        ImagePermitObservation::Prepared(transition) => {
            Ok(ImagePermitPreparation::Prepared(transition, prior))
        }
        ImagePermitObservation::SpecDrift(error) => match prior {
            Some(permit) => Ok(ImagePermitPreparation::Replay(permit)),
            None => Err(error),
        },
        ImagePermitObservation::Refused(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageUpdateConfirmation<T> {
    Applied(T),
    Replayed(T),
    StaleFence,
    Superseded,
}

// Rule — A committed or replayed write preserves its exact value. Displaced or stale custody confirms nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures image_update_confirmation_rule(observed, accepted)))]
pub fn image_update_confirmed<T>(observed: ImageUpdateConfirmation<T>) -> Option<T> {
    match observed {
        ImageUpdateConfirmation::Applied(value) | ImageUpdateConfirmation::Replayed(value) => {
            Some(value)
        }
        ImageUpdateConfirmation::StaleFence | ImageUpdateConfirmation::Superseded => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageRollbackIdentity<'a> {
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub target_generation: u64,
}

// Rule — Rollback finality belongs to the admitted allocation and its exact operation, original fence and target generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures image_rollback_finality_rule(allocation, admitted, finality, accepted)))]
pub fn image_rollback_finality_current(
    allocation: bool,
    admitted: ImageRollbackIdentity<'_>,
    finality: ImageRollbackIdentity<'_>,
) -> bool {
    allocation
        && admitted.operation_id == finality.operation_id
        && admitted.origin_fence == finality.origin_fence
        && admitted.target_generation == finality.target_generation
}

/// Existing anchor leg or a request to stop the original target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AnchorReservation<Leg> {
    Existing(Leg),
    StopSource,
}

// Rule — Reuse the original anchor leg when present and seek a stopped source only when it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_anchor_reservation_rule(read, result)))]
pub fn image_anchor_reservation<Leg>(read: Option<Leg>) -> AnchorReservation<Leg> {
    match read {
        Some(leg) => AnchorReservation::Existing(leg),
        None => AnchorReservation::StopSource,
    }
}

/// The provider's recorded stopped source and that source's launch closure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageStoppedSource<Permit> {
    Original(Option<Permit>),
    Target(Permit),
}

// Rule — Keep the runtime and launch permit together according to the exact stopped-source receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(selection => ensures image_rollback_stopped_source_rule(observed, original, target, selection)))]
pub fn image_rollback_stopped_source<T, Permit>(
    observed: ImageStoppedSource<Permit>,
    original: T,
    target: T,
) -> (T, Option<Permit>) {
    match observed {
        ImageStoppedSource::Original(closed) => (original, closed),
        ImageStoppedSource::Target(closed) => (target, Some(closed)),
    }
}

// Rule — Use the original request only when the stopped generation belongs to that original.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures image_anchor_source_rule(suspended_generation, original, target, source)))]
pub fn image_anchor_source<T>(suspended_generation: u64, original: (u64, T), target: T) -> T {
    if suspended_generation == original.0 {
        original.1
    } else {
        target
    }
}

// Rule — Reuse stopped scope evidence only for the requested generation, image and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(reuse_evidence => ensures image_resume_scope_rule(generation, image, home, observed_generation, observed_image, observed_home, reuse_evidence)))]
pub fn image_resume_scope_matches(
    generation: u64,
    image: Option<&str>,
    home: Option<&str>,
    observed_generation: u64,
    observed_image: &str,
    observed_home: &str,
) -> bool {
    let (Some(image), Some(home)) = (image, home) else {
        return false;
    };
    observed_generation == generation && image == observed_image && home == observed_home
}

// Rule — Reserve a resume permit only when the predecessor and transition carry the same provider object and resource version.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures image_resume_transition_rule(uid, revision, observed_uid, observed_revision, matches)))]
pub fn image_resume_transition_matches(
    uid: &str,
    revision: &str,
    observed_uid: &str,
    observed_revision: &str,
) -> bool {
    uid == observed_uid && revision == observed_revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImagePermitPredecessor<'a> {
    pub uid: &'a str,
    pub revision: &'a str,
    pub digest: &'a str,
    pub home: &'a str,
    pub image: &'a str,
    pub generation: u64,
    pub journal_recovery: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageLaunchPermit<'a> {
    pub runtime: &'a str,
    pub generation: u64,
    pub uid: &'a str,
    pub revision: &'a str,
    pub operation: &'a str,
    pub resume: bool,
    pub predecessor: Option<ImagePermitPredecessor<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ImageLaunchPermitRead<'a> {
    Live(Option<ImageLaunchPermit<'a>>),
    Replay(Option<ImageLaunchPermit<'a>>),
}

// Rule — A live read requires the exact admitted permit. A missing replay leaves the durable permit authoritative, and a present replay must match all its fields.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures image_launch_permit_rule(admitted, read, matched)))]
pub fn image_launch_permit_current(
    admitted: Option<ImageLaunchPermit<'_>>,
    read: ImageLaunchPermitRead<'_>,
) -> bool {
    let observed = match read {
        ImageLaunchPermitRead::Replay(None) => return true,
        ImageLaunchPermitRead::Live(observed) | ImageLaunchPermitRead::Replay(observed) => observed,
    };
    let (Some(admitted), Some(observed)) = (admitted, observed) else {
        return false;
    };
    admitted.runtime == observed.runtime
        && admitted.generation == observed.generation
        && admitted.uid == observed.uid
        && admitted.revision == observed.revision
        && admitted.operation == observed.operation
        && admitted.resume == observed.resume
        && match (admitted.predecessor, observed.predecessor) {
            (None, None) => true,
            (Some(admitted), Some(observed)) => {
                admitted.uid == observed.uid
                    && admitted.revision == observed.revision
                    && admitted.digest == observed.digest
                    && admitted.home == observed.home
                    && admitted.image == observed.image
                    && admitted.generation == observed.generation
                    && admitted.journal_recovery == observed.journal_recovery
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageStoppedRollback {
    pub suspended_generation: u64,
    pub parked_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageProbeBinding<'a> {
    pub image: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageUnlaunchedSource<'a> {
    /// No override means the original rendered runtime request.
    pub primary_override: Option<ImageProbeBinding<'a>>,
    pub parked_fallback: Option<ImageProbeBinding<'a>>,
}

// Rule — A retained rollback excludes Executing. During fencing, inspect the stopped target only for exact generation and retain the stored parked fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures image_unlaunched_source_rule(phase, target, original_image, rollback, source)))]
pub fn image_unlaunched_source<'a>(
    phase: OpExecPhase,
    target: ImageProbeBinding<'a>,
    original_image: &'a str,
    rollback: Option<ImageStoppedRollback>,
) -> Option<ImageUnlaunchedSource<'a>> {
    match (phase, rollback) {
        (_, None) => Some(ImageUnlaunchedSource {
            primary_override: None,
            parked_fallback: None,
        }),
        (OpExecPhase::Executing, Some(_)) => None,
        (OpExecPhase::FencingRollback, Some(rollback)) => Some(ImageUnlaunchedSource {
            primary_override: if rollback.suspended_generation == target.generation {
                Some(target)
            } else {
                None
            },
            parked_fallback: Some(ImageProbeBinding {
                image: original_image,
                generation: rollback.parked_generation,
            }),
        }),
    }
}

// Rule — Use the exact parked probe only when the primary inspection has no qualified predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_parked_probe_rule(primary, parked, result)))]
pub fn image_parked_probe<'a, Predecessor>(
    primary: Option<&Predecessor>,
    parked: Option<ImageProbeBinding<'a>>,
) -> Option<ImageProbeBinding<'a>> {
    if primary.is_some() {
        None
    } else {
        parked
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageTargetReadback<'a> {
    pub request_id: &'a str,
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub image: &'a str,
    pub original: RuntimeBindingEvidence<'a>,
    pub generation: u64,
}

// Rule — The reread target retains the exact request, operation, fence, image, original runtime binding and target generation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures image_target_readback_rule(admitted, observed, matches)))]
pub fn image_target_readback_matches(
    admitted: ImageTargetReadback<'_>,
    observed: ImageTargetReadback<'_>,
) -> bool {
    admitted.request_id == observed.request_id
        && admitted.operation_id == observed.operation_id
        && admitted.origin_fence == observed.origin_fence
        && admitted.image == observed.image
        && retained_binding_exact(Some(admitted.original), Some(observed.original))
        && admitted.generation == observed.generation
}

// Rule — The rollback uses the exact target returned by Store. An absent target loses custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_rollback_target_rule(observed, result)))]
pub fn image_rollback_target<T>(observed: Option<T>) -> Result<T, ImageUpdateRefusal> {
    match observed {
        Some(target) => Ok(target),
        None => Err(ImageUpdateRefusal::CustodyLost),
    }
}

// Rule — Retained runtime quiescence must be confirmed before image rollback effects proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_rollback_quiescence_rule(observed, result)))]
pub fn image_rollback_quiescence<E>(observed: Result<(), E>) -> Result<(), ImageUpdateRefusal> {
    match observed {
        Ok(()) => Ok(()),
        Err(_) => Err(ImageUpdateRefusal::RetryAfterSeconds(1)),
    }
}
