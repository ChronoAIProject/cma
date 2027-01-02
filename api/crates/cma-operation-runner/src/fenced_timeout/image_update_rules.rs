//! Image update permit, rollback source and anchor decisions.

use super::{Confirmed, PhaseBError, RollbackCause};
use crate::receiver::ReceiverQuiescence;
use cma_sandbox_contract::runtime::RuntimeTransitionAction;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorktreeStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_update_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartTarget<P> {
    Replay(P),
    ReadOriginalStop,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OriginalStop {
    ReserveTarget,
    SuspendThenReserve,
}

// Rule — Boot with the exact stored StartTarget permit or check original stop when no permit exists.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures start_target_result(read, plan)))]
pub fn start_target<P, E>(read: Result<Option<P>, E>) -> Result<StartTarget<P>, E> {
    match read {
        Ok(Some(permit)) => Ok(StartTarget::Replay(permit)),
        Ok(None) => Ok(StartTarget::ReadOriginalStop),
        Err(error) => Err(error),
    }
}

// Rule — Reserve directly only with observed stopped-provider evidence. Otherwise suspend the original first.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures original_stop_result(observed, plan)))]
pub fn original_stop<S, E>(observed: Result<Option<S>, E>) -> Result<OriginalStop, E> {
    match observed {
        Ok(Some(_)) => Ok(OriginalStop::ReserveTarget),
        Ok(None) => Ok(OriginalStop::SuspendThenReserve),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TargetStop<P> {
    OriginalAlreadyStopped { closed_launch: Option<P> },
    StopTarget { closed_launch: P },
    StopOriginal,
}

// Rule — Only a successfully closed launch allows acting on the target if the original cannot be confirmed stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures target_stop_result(closed_launch, original_observation, plan)))]
pub fn target_stop<P, E>(
    closed_launch: Option<P>,
    original_observation: Result<(), E>,
) -> TargetStop<P> {
    match original_observation {
        Ok(()) => TargetStop::OriginalAlreadyStopped { closed_launch },
        Err(_) => match closed_launch {
            Some(closed_launch) => TargetStop::StopTarget { closed_launch },
            None => TargetStop::StopOriginal,
        },
    }
}

// Rule — The anchor can reopen only with a positive, representable signed interval.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining => ensures anchor_budget_result(deadline, now, remaining)))]
pub fn anchor_budget_ms(deadline: i64, now: i64) -> Option<u64> {
    let remaining = i128::from(deadline) - i128::from(now);
    if remaining > 0 && remaining <= i128::from(i64::MAX) {
        Some(remaining as u64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AnchorNext<R> {
    PublishReopen(R),
    Yield,
    RetainedRuntimeUnverified,
    ReadServerTime,
}

// Rule — Recheck the anchor clock only after a retryable failure or a timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures anchor_attempt_result(attempt, next)))]
pub fn anchor_after_attempt<R, Delay, Wake>(
    attempt: Option<Result<R, PhaseBError<Delay, Wake>>>,
) -> AnchorNext<R> {
    match attempt {
        Some(Ok(receipt)) => AnchorNext::PublishReopen(receipt),
        Some(Err(PhaseBError::CustodyLost)) => AnchorNext::Yield,
        Some(Err(PhaseBError::RetainedRuntimeUnverified)) => AnchorNext::RetainedRuntimeUnverified,
        Some(Err(
            PhaseBError::RetryAfter(_)
            | PhaseBError::RetryNativeHomeAt { .. }
            | PhaseBError::Fatal
            | PhaseBError::CreateCredentialExpiry,
        ))
        | None => AnchorNext::ReadServerTime,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AnchorPark<E> {
    KeepOriginal,
    ParkSource,
    SuspendAnchor,
    Refuse(E),
}

// Rule — A stopped original keeps its binding. A stale owner cannot dispatch anchor suspension.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures anchor_park_result(source_stop, original_generation, source_generation, closed_launch, plan)))]
pub fn anchor_park_source<P, Delay, Wake>(
    source_stop: Result<(), PhaseBError<Delay, Wake>>,
    original_generation: Option<u64>,
    source_generation: u64,
    closed_launch: Option<P>,
) -> AnchorPark<PhaseBError<Delay, Wake>> {
    match source_stop {
        Ok(()) if original_generation == Some(source_generation) => AnchorPark::KeepOriginal,
        Ok(()) => AnchorPark::ParkSource,
        Err(error @ PhaseBError::CustodyLost) => AnchorPark::Refuse(error),
        Err(_) if closed_launch.is_some() => AnchorPark::SuspendAnchor,
        Err(error) => AnchorPark::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParkDecision<P, E> {
    Park(P),
    Yield,
    Refuse(E),
}

// Rule — Only the still-retained reservation authorizes parking with the exact observed predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures park_decision_result(predecessor, reservation, decision)))]
pub fn park_decision<P, E>(predecessor: P, reservation: Result<bool, E>) -> ParkDecision<P, E> {
    match reservation {
        Ok(true) => ParkDecision::Park(predecessor),
        Ok(false) => ParkDecision::Yield,
        Err(error) => ParkDecision::Refuse(error),
    }
}

// Rule — Reserve time for physical stop inside the fixed update budget. A late
// reservation still records its capped deadline, even when that deadline has passed.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures anchor_deadline_result(now, operation_deadline, deadline)))]
pub fn anchor_deadline_ms(now: i64, operation_deadline: i64) -> Option<i64> {
    if now <= 0 || operation_deadline <= 0 || now > i64::MAX - 60_000 {
        return None;
    }
    let latest = if operation_deadline <= 15_000 {
        1
    } else {
        operation_deadline - 15_000
    };
    let cap = now + 60_000;
    Some(if cap < latest { cap } else { latest })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageLeg {
    Target,
    Anchor,
}

// Rule — Both legs require the same numbered operation. The persisted phase
// determines which launch permit and which receipt may be used.
#[cfg_attr(verus_keep_ghost, verus_spec(leg => ensures image_leg_result(kind, phase, leg)))]
pub fn image_leg(kind: MajorOpKind, phase: OpExecPhase) -> Option<ImageLeg> {
    if !matches!(kind, MajorOpKind::UpdateSandboxImage) {
        return None;
    }
    match phase {
        OpExecPhase::Executing => Some(ImageLeg::Target),
        OpExecPhase::FencingRollback => Some(ImageLeg::Anchor),
    }
}

// Rule — A forward receipt can only commit the target. An anchored receipt
// must carry rollback evidence. A Revive receipt belongs to neither leg.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_reopen_receipt_result(leg, rollback, allowed)))]
pub fn image_reopen_receipt(leg: Option<ImageLeg>, rollback: bool) -> bool {
    matches!(
        (leg, rollback),
        (Some(ImageLeg::Target), false) | (Some(ImageLeg::Anchor), true)
    )
}

/// The worker distinguishes unverifiable runtime identity from a provider
/// that has yet to prove finality.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageRecoveryError {
    Unverified,
    FinalityRequired,
}

// Rule — Keep the recovery receipt. Retry and lost custody yield without
// one. Unverified identity and missing finality remain distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_recovery_outcome_result(observed, result)))]
pub fn image_recovery_outcome<T, Delay, Wake>(
    observed: Result<Option<T>, PhaseBError<Delay, Wake>>,
) -> Result<Option<T>, ImageRecoveryError> {
    match observed {
        Ok(receipt) => Ok(receipt),
        Err(
            PhaseBError::CustodyLost
            | PhaseBError::RetryAfter(_)
            | PhaseBError::RetryNativeHomeAt { .. },
        ) => Ok(None),
        Err(PhaseBError::RetainedRuntimeUnverified) => Err(ImageRecoveryError::Unverified),
        Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => {
            Err(ImageRecoveryError::FinalityRequired)
        }
    }
}

// Rule — Only the original allocation with a claim and no controller may
// enter unpublished recovery before the provider launch.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures image_recovery_claim_result(kind, sandbox, target, claim)))]
pub fn image_recovery_claim<'a>(
    kind: MajorOpKind,
    sandbox: &str,
    target: ReceiverQuiescence<'a>,
) -> Option<(&'a str, &'a str)> {
    match target {
        ReceiverQuiescence::Allocation {
            id,
            claim: Some(claim),
            controller: None,
        } if matches!(kind, MajorOpKind::UpdateSandboxImage) && id == sandbox => Some(claim),
        _ => None,
    }
}

// Rule — An unpublished source must have a quiescence receipt before Phase B
// can execute the target. An ordinary update has no such prerequisite.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures image_quiescence_required_result(quiescence, required)))]
pub fn image_quiescence_required(quiescence: Option<bool>) -> bool {
    matches!(quiescence, Some(false))
}

/// Claim coordinates shared by the retained Home and its native receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageRecoveryClaim<'a> {
    pub uid: &'a str,
    pub name: &'a str,
    pub sandbox_name: Option<&'a str>,
}

/// The successful reads from the unlaunched row under the current claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageRecoverySource<'a> {
    pub operation: &'a str,
    pub validated: bool,
    pub running: bool,
    pub original: bool,
    pub retained: ImageRecoveryClaim<'a>,
    pub version: &'a str,
    pub receipt: ImageRecoveryClaim<'a>,
    pub same_request: bool,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageRecoveryRead<'a> {
    Pending,
    Observed(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageRecoveryStep {
    Refuse,
    ReadHome,
    Admit,
}

// Rule — Read Home identity only after the current source, native claim and
// receipt agree. An unavailable or different Home cannot authorize recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_recovery_source_result(operation, claim, source, read, step)))]
pub fn image_recovery_source(
    operation: &str,
    claim: (&str, &str),
    source: ImageRecoverySource<'_>,
    read: ImageRecoveryRead<'_>,
) -> ImageRecoveryStep {
    if !source.validated
        || source.operation != operation
        || source.running
        || !source.original
        || claim.0.is_empty()
        || claim.1.is_empty()
        || source.retained.uid != claim.0
        || source.version != claim.1
        || source.retained.uid != source.receipt.uid
        || !source.same_request
        || source.retained.name != source.receipt.name
    {
        return ImageRecoveryStep::Refuse;
    }
    match (source.retained.sandbox_name, source.receipt.sandbox_name) {
        (None, None) => (),
        (Some(stored), Some(received)) if stored == received => (),
        _ => return ImageRecoveryStep::Refuse,
    }
    match read {
        ImageRecoveryRead::Pending => ImageRecoveryStep::ReadHome,
        ImageRecoveryRead::Observed(Some(home)) if home == source.home => ImageRecoveryStep::Admit,
        ImageRecoveryRead::Observed(_) => ImageRecoveryStep::Refuse,
    }
}

// Rule — Recovery quiescence can only update the same Sandbox and originating
// execution fence. The actual lease and attempt are rechecked by the write.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_recovery_fence_result(kind, phase, sandbox, parent, origin, observed, allowed)))]
pub fn image_recovery_fence(
    kind: MajorOpKind,
    phase: OpExecPhase,
    sandbox: &str,
    parent: &str,
    origin: u64,
    observed: Option<u64>,
) -> bool {
    sandbox == parent
        && matches!(kind, MajorOpKind::UpdateSandboxImage)
        && matches!(phase, OpExecPhase::Executing)
        && observed == Some(origin)
}

/// Identity that survives changes to the current writer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageIdentity<'a> {
    pub operation: &'a str,
    pub origin: u64,
    pub runtime: &'a str,
    pub target_generation: u64,
}

// Rule — The rollback source is the original at its provider generation or the target with a closed launch.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures image_finality_result(admitted, stopped, original_generation, suspended_generation, closed_launch, accepted)))]
pub fn image_finality<P>(
    admitted: ImageIdentity<'_>,
    stopped: ImageIdentity<'_>,
    original_generation: u64,
    suspended_generation: u64,
    closed_launch: Option<&P>,
) -> bool {
    admitted.operation == stopped.operation
        && admitted.origin == stopped.origin
        && admitted.runtime == stopped.runtime
        && admitted.target_generation == stopped.target_generation
        && (suspended_generation == original_generation
            || (suspended_generation == admitted.target_generation && closed_launch.is_some()))
}

/// Terminal event selection shared by existing image-update writers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageUpdateEvent<'a> {
    StatusOnly,
    Rotated(&'a str),
    MissingImage,
}

// Rule — Only a successful forward transition from Rotating to Active adds
// a Rotated event, carrying the exact nonempty image from the writer's evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(event => ensures image_event_result(before, after, rollback, image, event)))]
pub fn image_update_event(
    before: SandboxStatus,
    after: SandboxStatus,
    rollback: bool,
    image: Option<&str>,
) -> ImageUpdateEvent<'_> {
    if rollback
        || !matches!(
            (before, after),
            (SandboxStatus::Rotating, SandboxStatus::Active)
        )
    {
        return ImageUpdateEvent::StatusOnly;
    }
    match image {
        Some(value) if !value.is_empty() => ImageUpdateEvent::Rotated(value),
        _ => ImageUpdateEvent::MissingImage,
    }
}

/// Each existing image-update permit role, without its storage encoding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ImagePermitKind {
    SuspendOriginal,
    SuspendRollbackSource,
    StartTarget,
    SuspendTarget,
    StartAnchor,
    SuspendAnchor,
}

/// The generation that the persisted permit must name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PermitSource {
    Original,
    Target,
    Suspended,
    Anchor,
}

// Rule — Each of the six permit roles selects its own admitted generation.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures permit_source_result(kind, source)))]
pub fn permit_source(kind: ImagePermitKind) -> PermitSource {
    match kind {
        ImagePermitKind::SuspendOriginal
        | ImagePermitKind::SuspendRollbackSource
        | ImagePermitKind::StartTarget => PermitSource::Original,
        ImagePermitKind::SuspendTarget => PermitSource::Target,
        ImagePermitKind::StartAnchor => PermitSource::Suspended,
        ImagePermitKind::SuspendAnchor => PermitSource::Anchor,
    }
}

/// The two source generations from the exact retained rollback row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PermitAnchorGenerations {
    pub suspended_generation: u64,
    pub generation: u64,
}

// Rule — Use the exact provider source for the role. The original observation
// can fail only on roles that use it, and rollback roles require their row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_generation_result(source, original, target, anchor, missing, result)))]
pub fn permit_generation<E>(
    source: PermitSource,
    original: Result<u64, E>,
    target: u64,
    anchor: Option<PermitAnchorGenerations>,
    missing: E,
) -> Result<u64, E> {
    match source {
        PermitSource::Original => original,
        PermitSource::Target => Ok(target),
        PermitSource::Suspended => match anchor {
            Some(leg) => Ok(leg.suspended_generation),
            None => Err(missing),
        },
        PermitSource::Anchor => match anchor {
            Some(leg) => Ok(leg.generation),
            None => Err(missing),
        },
    }
}

/// Presence of persisted effects that disallow replacing a completed permit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaterEffects {
    pub target_launch: bool,
    pub rollback: bool,
    pub anchor_launch: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RefreshGuard {
    BeforeRollback,
    BeforeLaunch,
}

// Rule — A target suspend may be refreshed only before rollback reservation.
// A source suspend also needs a quiescent, unpublished source with no boot or launch.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures refresh_guard_result(kind, running, recovery, later, guard)))]
pub fn refresh_guard(
    kind: ImagePermitKind,
    running: bool,
    recovery: Option<(bool, bool)>,
    later: LaterEffects,
) -> Option<RefreshGuard> {
    if later.anchor_launch {
        return None;
    }
    if matches!(kind, ImagePermitKind::SuspendTarget) && !later.rollback {
        return Some(RefreshGuard::BeforeRollback);
    }
    if matches!(
        kind,
        ImagePermitKind::SuspendOriginal | ImagePermitKind::SuspendRollbackSource
    ) && !running
        && !later.target_launch
        && matches!(recovery, Some((false, true)))
    {
        return Some(RefreshGuard::BeforeLaunch);
    }
    None
}

// Rule — Retain the observed permit unless target suspend must observe a fresh version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reuse_permit_result(kind, prior, result)))]
pub fn reuse_permit<P>(kind: ImagePermitKind, prior: Option<P>) -> Result<P, Option<P>> {
    match prior {
        Some(permit) if !matches!(kind, ImagePermitKind::SuspendTarget) => Ok(permit),
        prior => Err(prior),
    }
}

// Rule — Only the authoritative applied or replayed slot can be used. Keep
// the absence of a permit distinct from loss of the operation fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_image_permit_result(observed, result)))]
pub fn confirmed_image_permit<P>(observed: Confirmed<Option<P>>) -> Result<Option<P>, ()> {
    match observed {
        Confirmed::Applied(permit) | Confirmed::Replayed(permit) => Ok(permit),
        Confirmed::StaleFence | Confirmed::Superseded => Err(()),
    }
}

// Rule — A write must return a permit. The read-only path can separately
// report absence, but it cannot authorize a provider call.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_image_write_result(observed, result)))]
pub fn confirmed_image_write<P>(observed: Confirmed<Option<P>>) -> Option<P> {
    match observed {
        Confirmed::Applied(permit) | Confirmed::Replayed(permit) => permit,
        Confirmed::StaleFence | Confirmed::Superseded => None,
    }
}

/// The failure observed at the Store or provider boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ImageEffectFailure {
    StaleFence,
    Conflict,
    NotFound,
    Unavailable,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageEffectDecision {
    CustodyLost,
    RetryAfterSeconds(u64),
    Fatal,
}

// Rule — A stale fence loses custody. Unpublished verification retries
// provider refusals, while ordinary provider work treats them as fatal.
#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures image_effect_failure_result(error, unpublished, decision)))]
pub fn image_effect_failure(error: ImageEffectFailure, unpublished: bool) -> ImageEffectDecision {
    match error {
        ImageEffectFailure::StaleFence
        | ImageEffectFailure::Conflict
        | ImageEffectFailure::NotFound => ImageEffectDecision::CustodyLost,
        ImageEffectFailure::Unavailable => ImageEffectDecision::RetryAfterSeconds(1),
        ImageEffectFailure::Refused if unpublished => ImageEffectDecision::RetryAfterSeconds(1),
        ImageEffectFailure::Refused => ImageEffectDecision::Fatal,
    }
}

/// The previously observed permit or the newly prepared transition and prior.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedImagePermit<P, T> {
    Retain(P),
    Prepare { transition: T, prior: Option<P> },
}

// Rule — Drift may reuse only a recorded permit. Successful preparation
// keeps the observed predecessor available for the guarded replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures prepared_image_permit_result(prior, prepared, drift, plan)))]
pub fn prepared_image_permit<P, T, E>(
    prior: Option<P>,
    prepared: Result<T, E>,
    drift: bool,
) -> Result<PreparedImagePermit<P, T>, E> {
    match (prepared, prior) {
        (Ok(transition), prior) => Ok(PreparedImagePermit::Prepare { transition, prior }),
        (Err(_), Some(permit)) if drift => Ok(PreparedImagePermit::Retain(permit)),
        (Err(error), _) => Err(error),
    }
}

/// The route for the admitted original, before touching the provider.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OriginalSuspend<R> {
    Ordinary,
    Inspect(R),
    Retry,
}

// Rule — An unpublished source requires a quiescence receipt even if it
// already has a boot. Only a quiescent, unlaunched source uses recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures original_suspend_result(recovery, quiescent, plan)))]
pub fn original_suspend<R>(recovery: Option<(R, bool)>, quiescent: bool) -> OriginalSuspend<R> {
    match recovery {
        None => OriginalSuspend::Ordinary,
        Some(_) if !quiescent => OriginalSuspend::Retry,
        Some((_, true)) => OriginalSuspend::Ordinary,
        Some((state, false)) => OriginalSuspend::Inspect(state),
    }
}

/// Preserve the order of provider stop, verification and permit refresh.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnpublishedSuspend<P> {
    Stopped,
    Refresh(P),
    Reserve,
}

// Rule — An already-applied suspend is complete only after physical absence
// is proved for the recorded permit. Otherwise keep the prior for refresh.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures unpublished_suspend_result(prior, stopped, plan)))]
pub fn unpublished_suspend<P>(prior: Option<P>, stopped: bool) -> UnpublishedSuspend<P> {
    match prior {
        None => UnpublishedSuspend::Reserve,
        Some(_) if stopped => UnpublishedSuspend::Stopped,
        Some(permit) => UnpublishedSuspend::Refresh(permit),
    }
}

// Rule — Only a Resume transition needs a startup-policy predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(inspect => ensures inspect_image_predecessor_result(action, inspect)))]
pub fn inspect_image_predecessor(action: RuntimeTransitionAction) -> bool {
    matches!(action, RuntimeTransitionAction::Resume)
}

/// The two distinct Store calls for a prepared transition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImagePermitRequest<P> {
    Reserve(P),
    Refresh { prior: P, proposed: P },
}

// Rule — A prior permit forces a guarded refresh. The proposed permit
// goes unchanged to either Store call.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures image_permit_request_result(prior, proposed, request)))]
pub fn image_permit_request<P>(prior: Option<P>, proposed: P) -> ImagePermitRequest<P> {
    match prior {
        None => ImagePermitRequest::Reserve(proposed),
        Some(prior) => ImagePermitRequest::Refresh { prior, proposed },
    }
}

/// The scoped provider observation and the value it carries to the adapter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoppedProvider<'a, P> {
    pub source: P,
    pub generation: u64,
    pub image: &'a str,
    pub home: &'a str,
}

// Rule — Only a matching stopped generation and image justify reading the
// adoption request's Home. Keep the provider value and its exact Home.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures stopped_provider_result(generation, image, observed, selected)))]
pub fn stopped_provider<'a, P>(
    generation: u64,
    image: Option<&str>,
    observed: Option<StoppedProvider<'a, P>>,
) -> Option<(P, &'a str)> {
    let Some(provider) = observed else {
        return None;
    };
    if provider.generation != generation || !matches!(image, Some(image) if image == provider.image)
    {
        return None;
    }
    Some((provider.source, provider.home))
}

// Rule — Reuse the actual stopped predecessor only after the requested
// Home matches the observation. Failed encoding falls back to inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures stopped_home_result(source, home, selected)))]
pub fn stopped_home<P>(source: (P, &str), home: Option<&str>) -> Option<P> {
    match home {
        Some(identity) if identity == source.1 => Some(source.0),
        _ => None,
    }
}

// Rule — A launch prepared against a different controller or provider
// revision must observe a new policy before any permit can be written.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_predecessor_result(uid, version, source_uid, source_version, result)))]
pub fn prepared_predecessor(
    uid: &str,
    version: &str,
    source_uid: &str,
    source_version: &str,
) -> bool {
    source_uid == uid && source_version == version
}

/// The observations made after the nonexecuting recovery plan was checked.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UnpublishedSource {
    pub recovery: bool,
    pub home: bool,
    pub suspended: bool,
    pub running: bool,
}

// Rule — A replaced or launched source loses custody before the second
// permit read. A missing source has the same outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures unpublished_source_result(observed, retained)))]
pub fn unpublished_source(observed: Option<UnpublishedSource>) -> bool {
    match observed {
        None => false,
        Some(source) => source.recovery && source.home && source.suspended && !source.running,
    }
}

/// The second permit read is conditional on the exact unpublished source.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnpublishedPermit<'a> {
    Pending,
    Missing,
    Observed(PermitPin<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnpublishedStep {
    Refuse,
    ReadPermit,
    Suspend,
}

// Rule — Only a still-unlaunched source may reread the permit. The exact
// returned permit alone authorizes suspension under the fresh placement.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures unpublished_continuation_result(source, held, read, step)))]
pub fn unpublished_continuation(
    source: Option<UnpublishedSource>,
    held: PermitPin<'_>,
    read: UnpublishedPermit<'_>,
) -> UnpublishedStep {
    if !unpublished_source(source) {
        return UnpublishedStep::Refuse;
    }
    match read {
        UnpublishedPermit::Pending => UnpublishedStep::ReadPermit,
        UnpublishedPermit::Observed(current) if exact_permit(held, current) => {
            UnpublishedStep::Suspend
        }
        UnpublishedPermit::Missing | UnpublishedPermit::Observed(_) => UnpublishedStep::Refuse,
    }
}

/// Exact transition coordinates. The stored resource version must be nonempty.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TransitionPin<'a> {
    pub operation: &'a str,
    pub runtime: &'a str,
    pub generation: u64,
    pub action: RuntimeTransitionAction,
    pub uid: &'a str,
    pub version: &'a str,
}

/// Source of a retained launch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LaunchSource<'a> {
    pub uid: &'a str,
    pub version: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub image: &'a str,
    pub request: &'a str,
    pub journal_recovery: bool,
}

/// All persisted fields used for replay and replacement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PermitPin<'a> {
    pub transition: TransitionPin<'a>,
    pub predecessor: Option<LaunchSource<'a>>,
}

// Rule — Only the exact stored permit is a replay, including the original
// startup policy, request digest and resource version.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures exact_permit_result(left, right, same)))]
pub fn exact_permit(left: PermitPin<'_>, right: PermitPin<'_>) -> bool {
    let a = left.transition;
    let b = right.transition;
    if a.operation != b.operation
        || a.runtime != b.runtime
        || a.generation != b.generation
        || a.uid != b.uid
        || a.version != b.version
        || !matches!(
            (a.action, b.action),
            (
                RuntimeTransitionAction::Resume,
                RuntimeTransitionAction::Resume
            ) | (
                RuntimeTransitionAction::Suspend,
                RuntimeTransitionAction::Suspend
            )
        )
    {
        return false;
    }
    match (left.predecessor, right.predecessor) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.uid == b.uid
                && a.version == b.version
                && a.generation == b.generation
                && a.home == b.home
                && a.image == b.image
                && a.request == b.request
                && a.journal_recovery == b.journal_recovery
        }
        _ => false,
    }
}

/// A permit's expected transition identity is pinned by admission and its role.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TransitionBinding<'a> {
    pub operation: &'a str,
    pub runtime: &'a str,
    pub generation: u64,
    pub action: RuntimeTransitionAction,
    pub uid: &'a str,
}

// Rule — Reject mismatches before consulting the retained Home. Only a launch
// with a predecessor may require that second read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_transition_result(expected, observed, source, result)))]
pub fn permit_transition<T>(
    expected: TransitionBinding<'_>,
    observed: TransitionPin<'_>,
    source: Option<T>,
) -> Result<Option<T>, ()> {
    if expected.operation != observed.operation
        || expected.runtime != observed.runtime
        || expected.generation != observed.generation
        || expected.uid != observed.uid
        || observed.version.is_empty()
    {
        return Err(());
    }
    match (expected.action, observed.action, source) {
        (RuntimeTransitionAction::Suspend, RuntimeTransitionAction::Suspend, None) => Ok(None),
        (RuntimeTransitionAction::Resume, RuntimeTransitionAction::Resume, Some(source)) => {
            Ok(Some(source))
        }
        _ => Err(()),
    }
}

// Rule — The retained source must match the precise launch, Home and image.
// Starting the anchor from a stopped target uses the target as predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures launch_source_result(transition, source, home, target_generation, original_image, target_image, accepted)))]
pub fn launch_source(
    transition: TransitionPin<'_>,
    source: LaunchSource<'_>,
    home: &str,
    target_generation: u64,
    original_image: &str,
    target_image: &str,
) -> bool {
    let image = if transition.generation == target_generation {
        target_image
    } else {
        original_image
    };
    source.uid == transition.uid
        && source.version == transition.version
        && source.generation == transition.generation
        && source.home == home
        && source.image == image
}

/// A permit request can replay, insert into an absent slot, or inspect the
/// original fields for a guarded replacement. Only the last route may refresh.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PermitWrite {
    Replay,
    Insert,
    CheckReplacement,
    MissingProposal,
    Superseded,
}

// Rule — A read returns the stored slot, including absence. A replacement
// must start at the exact prior permit and supply a candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures permit_write_result(stored, prior, proposed, plan)))]
pub fn permit_write(
    stored: Option<PermitPin<'_>>,
    prior: Option<PermitPin<'_>>,
    proposed: Option<PermitPin<'_>>,
) -> PermitWrite {
    match (stored, prior, proposed) {
        (None, None, None) | (Some(_), None, None) => PermitWrite::Replay,
        (None, None, Some(_)) => PermitWrite::Insert,
        (Some(stored), None, Some(proposed)) => {
            if exact_permit(stored, proposed) {
                PermitWrite::Replay
            } else {
                PermitWrite::Superseded
            }
        }
        (Some(stored), Some(prior), proposal) => {
            if !exact_permit(stored, prior) {
                PermitWrite::Superseded
            } else if proposal.is_none() {
                PermitWrite::MissingProposal
            } else {
                PermitWrite::CheckReplacement
            }
        }
        (None, Some(_), _) => PermitWrite::Superseded,
    }
}

/// The persisted value and the coordinates borrowed from that value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PermitEntry<'a, P> {
    pub value: &'a P,
    pub pin: PermitPin<'a>,
}

/// The three slots read under the transaction's current fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PermitRevision<'a, P> {
    pub stored: Option<PermitEntry<'a, P>>,
    pub prior: Option<PermitEntry<'a, P>>,
    pub proposed: Option<PermitEntry<'a, P>>,
}

/// A replacement compares the observed BSON and excludes the named later effects.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PermitChange<'a, P> {
    Replay(Option<&'a P>),
    Insert(&'a P),
    Replace {
        prior: &'a P,
        permit: &'a P,
        guard: RefreshGuard,
    },
    MissingProposal,
    Superseded,
}

// Rule — A stale prior or a later effect wins over candidate errors. A matching
// candidate may replay only after all the replacement checks have succeeded.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures permit_change_result(revision, kind, running, recovery, later, validation, plan)))]
pub fn plan_permit_change<'a, P, E>(
    revision: PermitRevision<'a, P>,
    kind: ImagePermitKind,
    running: bool,
    recovery: Option<(bool, bool)>,
    later: LaterEffects,
    validation: Result<(), E>,
) -> Result<PermitChange<'a, P>, E> {
    let stored = match &revision.stored {
        Some(entry) => Some(entry.pin),
        None => None,
    };
    let prior = match &revision.prior {
        Some(entry) => Some(entry.pin),
        None => None,
    };
    let proposed = match &revision.proposed {
        Some(entry) => Some(entry.pin),
        None => None,
    };
    match permit_write(stored, prior, proposed) {
        PermitWrite::Replay => Ok(PermitChange::Replay(match revision.stored {
            Some(entry) => Some(entry.value),
            None => None,
        })),
        PermitWrite::Insert => match revision.proposed {
            Some(entry) => Ok(PermitChange::Insert(entry.value)),
            None => Ok(PermitChange::MissingProposal),
        },
        PermitWrite::Superseded => Ok(PermitChange::Superseded),
        PermitWrite::MissingProposal => Ok(PermitChange::MissingProposal),
        PermitWrite::CheckReplacement => {
            let (Some(previous), Some(next)) = (revision.prior, revision.proposed) else {
                return Ok(PermitChange::MissingProposal);
            };
            let Some(guard) = refresh_guard(kind, running, recovery, later) else {
                return Ok(PermitChange::Superseded);
            };
            if let Err(error) = validation {
                return Err(error);
            }
            if exact_permit(next.pin, previous.pin) {
                return Ok(PermitChange::Replay(match revision.stored {
                    Some(entry) => Some(entry.value),
                    None => None,
                }));
            }
            Ok(PermitChange::Replace {
                prior: previous.value,
                permit: next.value,
                guard,
            })
        }
    }
}

/// The original image pin as decoded from the current numbered row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageTargetRead<'a> {
    pub operation: &'a str,
    pub origin: u64,
    pub generation: u64,
    pub original_image: &'a str,
    pub rollback_image: Option<&'a str>,
    pub immutable_target: bool,
}

// Rule — A retained target belongs to this original operation, fence and
// generation, with the recorded rollback image still present on the row.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures image_target_read_result(operation, origin, generation, target, accepted)))]
pub fn image_target_read(
    operation: &str,
    origin: u64,
    generation: u64,
    target: ImageTargetRead<'_>,
) -> bool {
    target.operation == operation
        && target.origin == origin
        && target.generation == generation
        && matches!(target.rollback_image, Some(image) if image == target.original_image)
        && target.immutable_target
}

// Rule — A stored anchor must use the representable successor and carry a
// positive absolute deadline. It can already be expired when read.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures stored_anchor_result(target, generation, deadline, valid)))]
pub fn stored_anchor(target: u64, generation: u64, deadline: i64) -> bool {
    target < u64::MAX && generation == target + 1 && deadline > 0
}

// Rule — Compare the closed launch against the exact transition from the
// retained StartTarget slot, including the two absent observations.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures closed_target_result(closed, recorded, matches)))]
pub fn closed_target(
    closed: Option<TransitionPin<'_>>,
    recorded: Option<TransitionPin<'_>>,
) -> bool {
    match (closed, recorded) {
        (None, None) => true,
        (Some(left), Some(right)) => exact_permit(
            PermitPin {
                transition: left,
                predecessor: None,
            },
            PermitPin {
                transition: right,
                predecessor: None,
            },
        ),
        _ => false,
    }
}

/// Use the observed rollback reservation on replay, including its old deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReserveAnchor<P> {
    Replay(P),
    Insert(P),
    Refuse,
}

// Rule — Replaying the same closed finality preserves the original
// reservation, even when a later clock sample would shorten its window.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures reserve_anchor_result(stored, proposed, plan)))]
pub fn reserve_anchor<P>(stored: Option<(P, bool)>, proposed: P) -> ReserveAnchor<P> {
    match stored {
        None => ReserveAnchor::Insert(proposed),
        Some((leg, true)) => ReserveAnchor::Replay(leg),
        Some((_, false)) => ReserveAnchor::Refuse,
    }
}

/// The immutable reservation as read under the current custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AnchorReservation<'a> {
    pub target: ImageIdentity<'a>,
    pub suspended_generation: u64,
    pub closed_launch: Option<TransitionPin<'a>>,
    pub generation: u64,
    pub deadline: i64,
}

// Rule — A parked source needs the same deadline, generations and complete closure.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures anchor_reservation_result(held, observed, retained)))]
pub fn anchor_reservation(
    held: AnchorReservation<'_>,
    observed: Option<AnchorReservation<'_>>,
) -> bool {
    let Some(current) = observed else {
        return false;
    };
    if held.deadline != current.deadline
        || held.generation != current.generation
        || held.suspended_generation != current.suspended_generation
        || held.target.operation != current.target.operation
        || held.target.origin != current.target.origin
        || held.target.runtime != current.target.runtime
        || held.target.target_generation != current.target.target_generation
    {
        return false;
    }
    closed_target(held.closed_launch, current.closed_launch)
}

/// An eligible forward or rollback publication and the image it must retain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImagePublication {
    Target,
    Restored,
    Paused,
}

// Rule — Select the admitted leg and exact terminal state, excluding all
// other states and any target publication with a rollback receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_publication_result(rollback, status, result)))]
pub fn image_publication(rollback: bool, status: SandboxStatus) -> Option<ImagePublication> {
    match (rollback, status) {
        (false, SandboxStatus::Active) => Some(ImagePublication::Target),
        (true, SandboxStatus::Active) => Some(ImagePublication::Restored),
        (true, SandboxStatus::Paused) => Some(ImagePublication::Paused),
        _ => None,
    }
}

/// A permit transaction commits only the proposed write. Replays and
/// read-only results return the exact original confirmation after abort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImagePermitStage<P, E> {
    Commit(P),
    Abort(Result<Confirmed<Option<P>>, E>),
}

// Rule — No absent permit can authorize a write, even on Applied.
#[cfg_attr(verus_keep_ghost, verus_spec(stage => ensures image_permit_stage_result(staged, stage)))]
pub fn image_permit_stage<P, E>(staged: Result<Confirmed<Option<P>>, E>) -> ImagePermitStage<P, E> {
    match staged {
        Ok(Confirmed::Applied(Some(permit))) => ImagePermitStage::Commit(permit),
        other => ImagePermitStage::Abort(other),
    }
}

// Rule — The terminal receipt must name the exact current execution leg.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_publication_scope_result(kind, phase, rollback, allowed)))]
pub fn image_publication_scope(kind: MajorOpKind, phase: OpExecPhase, rollback: bool) -> bool {
    use MajorOpKind::UpdateSandboxImage;
    use OpExecPhase::{Executing, FencingRollback};
    matches!(
        (kind, phase, rollback),
        (UpdateSandboxImage, Executing, false) | (UpdateSandboxImage, FencingRollback, true)
    )
}

/// The failure observed by the owner while the original image is restored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImageFailure {
    pub class: &'static str,
    pub detail: &'static str,
}

// Rule — A deadline and a provider refusal retain distinct public failures.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures image_rollback_failure_result(cause, failure)))]
pub fn image_rollback_failure(cause: RollbackCause) -> ImageFailure {
    match cause {
        RollbackCause::Deadline => ImageFailure {
            class: "runtime_update_failed",
            detail: "the runtime image update timed out",
        },
        RollbackCause::EffectRefused | RollbackCause::CreateCredentialExpiry => ImageFailure {
            class: "terminal_validation",
            detail: "the runtime image update was refused",
        },
    }
}

/// The failure record selected for the current rollback marker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageRollbackMarker<F> {
    Keep,
    Record(F),
    RecordCause,
}

// Rule — A previously recorded failure is preserved. Its presence under
// an already fenced rollback makes the marker a replay.
#[cfg_attr(verus_keep_ghost, verus_spec(marker => ensures image_rollback_marker_result(phase, existing, marker)))]
pub fn image_rollback_marker<F>(phase: OpExecPhase, existing: Option<F>) -> ImageRollbackMarker<F> {
    match existing {
        None => ImageRollbackMarker::RecordCause,
        Some(_) if matches!(phase, OpExecPhase::FencingRollback) => ImageRollbackMarker::Keep,
        Some(failure) => ImageRollbackMarker::Record(failure),
    }
}

/// A terminal record is written only to the outstanding admitted request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImageFailureWrite<'a> {
    pub failed_at: &'a str,
    pub observed_image: &'a str,
}

// Rule — Complete only the started, nonterminal request for the exact
// failed target. The receipt records the original image and publication time.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures image_failure_write_result(target, request, started, completed, failed, at, restored, write)))]
pub fn image_failure_write<'a>(
    target: &str,
    request: &str,
    started: bool,
    completed: bool,
    failed: bool,
    at: &'a str,
    restored: &'a str,
) -> Option<ImageFailureWrite<'a>> {
    if request != target || !started || completed || failed {
        return None;
    }
    Some(ImageFailureWrite {
        failed_at: at,
        observed_image: restored,
    })
}

/// The receipt predicate available at the point where the staged row failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ImageTerminalReplay {
    Displaced,
    NoStagedRow,
}

// Rule — An exact majority or transaction read confirms replay. Otherwise
// a displaced write remains stale and a missing staged row is superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_terminal_replay_result(reason, found, result)))]
pub fn image_terminal_replay(reason: ImageTerminalReplay, found: bool) -> Confirmed<()> {
    match (reason, found) {
        (_, true) => Confirmed::Replayed(()),
        (ImageTerminalReplay::Displaced, false) => Confirmed::StaleFence,
        (ImageTerminalReplay::NoStagedRow, false) => Confirmed::Superseded,
    }
}

/// A terminal transaction must carry the exact write needed for readback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageTerminalStage<W, E> {
    Commit(W),
    Abort(Result<Confirmed<()>, E>),
}

// Rule — Commit only a staged Applied receipt with its actual write.
// Every other result keeps its original confirmation or domain failure.
#[cfg_attr(verus_keep_ghost, verus_spec(stage => ensures image_terminal_stage_result(staged, stage)))]
pub fn image_terminal_stage<W, E>(
    staged: Result<(Confirmed<()>, Option<W>), E>,
) -> ImageTerminalStage<W, E> {
    match staged {
        Ok((Confirmed::Applied(_), Some(write))) => ImageTerminalStage::Commit(write),
        Ok((result, _)) => ImageTerminalStage::Abort(Ok(result)),
        Err(error) => ImageTerminalStage::Abort(Err(error)),
    }
}

// Rule — The original may be retained verbatim. An anchor stop must name the
// same runtime and original image at the reserved generation.
#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures paused_image_source_result(original, suspended, anchor, generation)))]
pub fn paused_image_source(
    original: PublishedBinding<'_>,
    suspended: PublishedBinding<'_>,
    anchor: u64,
) -> Option<u64> {
    let Some(generation) = suspended.generation else {
        return None;
    };
    if suspended.runtime != original.runtime || suspended.image != original.image {
        return None;
    }
    if generation == anchor {
        return Some(generation);
    }
    if original.generation != Some(generation) || original.bound_at != suspended.bound_at {
        return None;
    }
    match (original.boot, suspended.boot) {
        (None, None) => Some(generation),
        (Some(old), Some(stopped)) if old == stopped => Some(generation),
        _ => None,
    }
}

/// Coordinates from the locked Sandbox and the candidate publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageTerminalParent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub revision: u64,
}

// Rule — A terminal proposal may replace only the exact parent at its next
// representable revision, retaining its Home and a canonical receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_terminal_parent_result(current, next, same_home, receipt_valid, valid)))]
pub fn image_terminal_parent(
    current: ImageTerminalParent<'_>,
    next: ImageTerminalParent<'_>,
    same_home: bool,
    receipt_valid: bool,
) -> bool {
    receipt_valid
        && current.sandbox == next.sandbox
        && current.owner == next.owner
        && same_home
        && current.revision < u64::MAX
        && next.revision == current.revision + 1
}

/// The accepted provider evidence from the selected publication leg.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageTerminalLeg<'a> {
    Target {
        generation: u64,
        image: &'a str,
    },
    Restored {
        generation: u64,
        deadline: i64,
        original: &'a str,
    },
    Paused {
        generation: u64,
        deadline: i64,
        original: &'a str,
        runtime: &'a str,
        dispatch_present: bool,
        running: bool,
    },
}

/// Values used in the terminal receipt and in the active rollback write guard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImageTerminalWrite<'a> {
    pub generation: u64,
    pub image: &'a str,
    pub rollback_deadline: Option<i64>,
    pub anchor_deadline: Option<i64>,
}

// Rule — A paused receipt records the anchor deadline but is allowed to
// settle after it. Only a restored runtime needs the active anchor guard.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures image_terminal_write_result(leg, retained, high_water, followup, write)))]
pub fn image_terminal_write<'a>(
    leg: ImageTerminalLeg<'a>,
    retained: Option<PublishedBinding<'a>>,
    high_water: u64,
    followup: bool,
) -> Option<ImageTerminalWrite<'a>> {
    if followup {
        return None;
    }
    let (generation, actual, rollback_deadline, anchor_deadline) = match leg {
        ImageTerminalLeg::Target { generation, image } => (generation, image, None, None),
        ImageTerminalLeg::Restored {
            generation,
            deadline,
            original,
        } => (generation, original, Some(deadline), Some(deadline)),
        ImageTerminalLeg::Paused {
            generation,
            deadline,
            original,
            runtime,
            dispatch_present,
            running,
        } => {
            if dispatch_present
                || running
                || !matches!(retained, Some(binding) if binding.runtime == runtime && binding.image == original)
            {
                return None;
            }
            (generation, original, Some(deadline), None)
        }
    };
    if generation != high_water {
        return None;
    }
    Some(ImageTerminalWrite {
        generation,
        image: actual,
        rollback_deadline,
        anchor_deadline,
    })
}

/// The runtime attachment named by a reopen receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReopenBinding<'a> {
    pub runtime: &'a str,
    pub generation: u64,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublishedBinding<'a> {
    pub runtime: &'a str,
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
    pub image: &'a str,
    pub bound_at: &'a str,
}

// Rule — Publish only the exact reopened runtime and the admitted image and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures active_image_binding_result(image, generation, dispatch, binding, accepted)))]
pub fn active_image_binding(
    image: &str,
    generation: u64,
    dispatch: ReopenBinding<'_>,
    binding: Option<PublishedBinding<'_>>,
) -> bool {
    let Some(runtime) = binding else {
        return false;
    };
    runtime.image == image
        && runtime.runtime == dispatch.runtime
        && runtime.generation == Some(generation)
        && dispatch.generation == generation
        && matches!(runtime.boot, Some(boot) if boot == dispatch.boot)
}

/// The original operation and binding available to unpublished recovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OriginalProvider<'a> {
    pub operation: &'a str,
    pub validated: bool,
    pub suspended: Option<PublishedBinding<'a>>,
    pub provider_generation: u64,
}

// Rule — An unpublished provider can supply its generation only for the
// exact admitted operation and suspended runtime. Otherwise use the binding.
#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures original_provider_result(operation, original, recovery, generation)))]
pub fn original_provider_generation(
    operation: &str,
    original: PublishedBinding<'_>,
    recovery: Option<OriginalProvider<'_>>,
) -> Option<u64> {
    let Some(recovery) = recovery else {
        return original.generation;
    };
    let Some(suspended) = recovery.suspended else {
        return None;
    };
    if !recovery.validated
        || recovery.operation != operation
        || suspended.runtime != original.runtime
        || suspended.generation != original.generation
        || suspended.image != original.image
        || suspended.bound_at != original.bound_at
    {
        return None;
    }
    match (suspended.boot, original.boot) {
        (Some(a), Some(b)) if a == b => Some(recovery.provider_generation),
        (None, None) => Some(recovery.provider_generation),
        _ => None,
    }
}

/// Coordinates from the acquired operation, the route and the retained Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PermitAuthority<'a> {
    pub operation: &'a str,
    pub runtime: &'a str,
    pub action: RuntimeTransitionAction,
    pub uid: Option<&'a str>,
}

/// Only a qualified launch may read the retained Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PermitValidation<'a> {
    Ready,
    ReadHome {
        transition: TransitionPin<'a>,
        source: LaunchSource<'a>,
    },
}

// Rule — Check generation and controller custody even on an empty permit
// read. Only a matching launch may consume the observed Home identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_validation_result(authority, generation, permit, conflict, result)))]
pub fn validate_image_permit<'a, E>(
    authority: PermitAuthority<'_>,
    generation: Result<u64, E>,
    permit: Option<PermitPin<'a>>,
    conflict: E,
) -> Result<PermitValidation<'a>, E> {
    let generation = match generation {
        Ok(generation) => generation,
        Err(error) => return Err(error),
    };
    let Some(uid) = authority.uid else {
        return Err(conflict);
    };
    let Some(permit) = permit else {
        return Ok(PermitValidation::Ready);
    };
    let source = permit_transition(
        TransitionBinding {
            operation: authority.operation,
            runtime: authority.runtime,
            generation,
            action: authority.action,
            uid,
        },
        permit.transition,
        permit.predecessor,
    );
    match source {
        Err(()) => Err(conflict),
        Ok(None) => Ok(PermitValidation::Ready),
        Ok(Some(source)) => Ok(PermitValidation::ReadHome {
            transition: permit.transition,
            source,
        }),
    }
}

/// Evidence for the existing memory publication under its store lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MemoryImageEvidence<'a> {
    pub target: &'a str,
    pub source_generation: u64,
    pub high_water: u64,
    pub original: Option<&'a str>,
    pub rollback_image: Option<&'a str>,
    pub at: &'a str,
    pub resume_pause: bool,
    pub needs_credential: bool,
    pub quiescent: bool,
    pub unpublished: bool,
    pub valid_binding: bool,
    pub retained_transition: bool,
    pub provisioning: bool,
}

/// Publication on an already bound runtime or on a new generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryImageWrite {
    Retain,
    Bind(u64),
    Refuse,
}

// Rule — Keep the exact current binding or advance one generation under the
// recorded rollback image. A new binding needs the exact publication time.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures memory_image_binding_result(evidence, binding, attached, plan)))]
pub fn memory_image_binding(
    evidence: MemoryImageEvidence<'_>,
    binding: PublishedBinding<'_>,
    attached: Option<PublishedBinding<'_>>,
) -> MemoryImageWrite {
    let Some(generation) = binding.generation else {
        return MemoryImageWrite::Refuse;
    };
    let Some(rollback_image) = evidence.rollback_image else {
        return MemoryImageWrite::Refuse;
    };
    let Some(boot) = binding.boot else {
        return MemoryImageWrite::Refuse;
    };
    if evidence.resume_pause
        || evidence.needs_credential
        || !evidence.quiescent
        || evidence.unpublished
        || !evidence.valid_binding
        || binding.image != evidence.target
        || generation <= evidence.source_generation
    {
        return MemoryImageWrite::Refuse;
    }
    if let Some(current) = attached {
        if current.runtime == binding.runtime
            && current.generation == binding.generation
            && matches!(current.boot, Some(current_boot) if current_boot == boot)
            && current.image == binding.image
            && current.bound_at == binding.bound_at
        {
            return if generation == evidence.high_water {
                MemoryImageWrite::Retain
            } else {
                MemoryImageWrite::Refuse
            };
        }
    }
    if evidence.retained_transition
        || evidence.provisioning
        || evidence.high_water == u64::MAX
        || generation != evidence.high_water + 1
        || !matches!(evidence.original, Some(original) if original == rollback_image)
        || binding.bound_at != evidence.at
    {
        return MemoryImageWrite::Refuse;
    }
    MemoryImageWrite::Bind(generation)
}

/// Observations from rebuilding the proposed parent under the memory lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryImageRead {
    Pending,
    Validated(bool),
    Finished { completed: bool, exact: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryImageStep {
    Refuse,
    Bind(u64),
    Complete,
    Accept,
}

// Rule — Reuse the retained binding or validate the newly selected generation
// before completing the request. Only a whole matching parent can be saved.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures memory_image_publication_result(plan, read, step)))]
pub fn memory_image_publication(plan: &MemoryImageWrite, read: MemoryImageRead) -> MemoryImageStep {
    match (plan, read) {
        (MemoryImageWrite::Bind(generation), MemoryImageRead::Pending) => {
            MemoryImageStep::Bind(*generation)
        }
        (MemoryImageWrite::Retain, MemoryImageRead::Pending)
        | (MemoryImageWrite::Bind(_), MemoryImageRead::Validated(true)) => {
            MemoryImageStep::Complete
        }
        (
            MemoryImageWrite::Retain | MemoryImageWrite::Bind(_),
            MemoryImageRead::Finished {
                completed: true,
                exact: true,
            },
        ) => MemoryImageStep::Accept,
        _ => MemoryImageStep::Refuse,
    }
}

/// Coordinates shared by the retained dispatch and the qualified Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DispatchIdentity<'a> {
    pub runtime: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
}

// Rule — Require a canonical payload and a distinct, canonical boot on
// the exact admitted receiver before dispatch or replay.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures dispatch_receiver_result(expected, observed, original_boot, boot, digest_valid, valid)))]
pub fn dispatch_receiver(
    expected: DispatchIdentity<'_>,
    observed: DispatchIdentity<'_>,
    original_boot: Option<&str>,
    boot: &str,
    digest_valid: bool,
) -> bool {
    if !digest_valid
        || expected.runtime != observed.runtime
        || expected.sandbox != observed.sandbox
        || expected.generation != observed.generation
        || expected.home != observed.home
        || matches!(original_boot, Some(previous) if previous == boot)
    {
        return false;
    }
    let bytes = boot.as_bytes();
    bytes.len() == 32
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == dispatch_boot_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}

/// The prior target dispatch may be checked only on the rollback leg.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DispatchCheck {
    ReadTarget,
    Accept,
    Refuse,
}

// Rule — Validate the proposed receiver first. For rollback, the previous
// target must itself be valid and carry a different boot if present.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures dispatch_predecessor_result(phase, current, boot, previous, check)))]
pub fn dispatch_predecessor(
    phase: OpExecPhase,
    current: bool,
    boot: &str,
    previous: Option<Option<(bool, &str)>>,
) -> DispatchCheck {
    if !current {
        return DispatchCheck::Refuse;
    }
    if matches!(phase, OpExecPhase::Executing) {
        return DispatchCheck::Accept;
    }
    match previous {
        None => DispatchCheck::ReadTarget,
        Some(None) => DispatchCheck::Accept,
        Some(Some((valid, prior_boot))) if valid && prior_boot != boot => DispatchCheck::Accept,
        Some(Some(_)) => DispatchCheck::Refuse,
    }
}

/// A single guarded dispatch write or a strict deadline check for a replay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DispatchWrite<'a, P> {
    Insert(&'a P),
    CheckDeadline,
    Superseded,
}

// Rule — A different stored batch cannot authorize a replay, even if it
// names the same receiver. Only a missing slot can take a new batch.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures dispatch_write_result(proposed, observed, plan)))]
pub fn dispatch_write<'a, P>(proposed: &'a P, observed: Option<bool>) -> DispatchWrite<'a, P> {
    match observed {
        None => DispatchWrite::Insert(proposed),
        Some(true) => DispatchWrite::CheckDeadline,
        Some(false) => DispatchWrite::Superseded,
    }
}

// Rule — Only the live, deadline-guarded read can confirm a stored batch.
// A driver failure must never be reported as an ordinary supersession.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_replay_result(read, result)))]
pub fn dispatch_replay<E>(read: Result<bool, E>) -> Result<Confirmed<()>, E> {
    match read {
        Ok(true) => Ok(Confirmed::Replayed(())),
        Ok(false) => Ok(Confirmed::Superseded),
        Err(error) => Err(error),
    }
}

/// A stopped-source probe may use the original only while its launch
/// is still absent, or once that exact launch has been closed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UnlaunchedEvidence {
    pub target_launch: bool,
    pub target_dispatch: bool,
    pub closed_launch: bool,
}

// Rule — Executing already required absence of its own launch and dispatch
// in the query. Fencing rollback also needs closure for any forward effect.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures unlaunched_image_source_result(phase, evidence, allowed)))]
pub fn unlaunched_image_source(phase: OpExecPhase, evidence: UnlaunchedEvidence) -> bool {
    matches!(phase, OpExecPhase::Executing)
        || evidence.closed_launch
        || (!evidence.target_launch && !evidence.target_dispatch)
}

// Rule — The first excess row refuses the entire cohort before its driver
// result or document is decoded. Under the cap retain the exact read.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures image_participant_row_result(count, maximum, read, row)))]
pub fn image_participant_row<T, E>(
    count: usize,
    maximum: usize,
    read: Result<T, E>,
) -> Option<Result<T, E>> {
    if count == maximum {
        None
    } else {
        Some(read)
    }
}

/// An Agent read in the same transaction as the participant snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageParticipant<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub status: AgentStatus,
    pub active_turn: bool,
    pub turn_timeout: bool,
}

// Rule — Only idle Paused Agents of this exact owner and parent may advance
// to a Worktree lookup. Competing turns and timeouts both disqualify a slot.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_participant_result(owner, sandbox, agent, valid)))]
pub fn image_participant(owner: &str, sandbox: &str, agent: ImageParticipant<'_>) -> bool {
    matches!(agent.status, AgentStatus::Paused)
        && agent.owner == owner
        && agent.sandbox == sandbox
        && !agent.active_turn
        && !agent.turn_timeout
}

// Rule — A reopened Agent must still own its original Ready Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_worktree_result(status, assigned, agent, valid)))]
pub fn image_worktree(status: WorktreeStatus, assigned: Option<&str>, agent: &str) -> bool {
    matches!(status, WorktreeStatus::Ready) && matches!(assigned, Some(owner) if owner == agent)
}

/// The current credential and its record in the terminal transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImagePublicationCredential {
    pub identity_matches: bool,
    pub unchanged: bool,
    pub current: bool,
    pub pending: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageCredentialRead {
    Pending,
    Source(bool),
    Connection(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageCredentialStep {
    CheckSource,
    CheckConnection,
    Publish,
    Refuse,
}

// Rule — The stored material must first name this owner, Sandbox and
// authority. Only its verified source can initiate a connection check.
// The terminal write must keep that authority current and unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_publication_material_result(current, read, step)))]
pub fn image_publication_material(
    current: ImagePublicationCredential,
    read: ImageCredentialRead,
) -> ImageCredentialStep {
    if !current.identity_matches {
        return ImageCredentialStep::Refuse;
    }
    match read {
        ImageCredentialRead::Pending => ImageCredentialStep::CheckSource,
        ImageCredentialRead::Source(true) => ImageCredentialStep::CheckConnection,
        ImageCredentialRead::Connection(true)
            if current.unchanged && current.current && !current.pending =>
        {
            ImageCredentialStep::Publish
        }
        _ => ImageCredentialStep::Refuse,
    }
}

// Rule — The receipt must cover the exact cohort and the retained list of
// directory removals, even when the cohort is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_publication_roster_result(count, changes, tombstones_match, valid)))]
pub fn image_publication_roster(count: usize, changes: usize, tombstones_match: bool) -> bool {
    count == changes && tombstones_match
}

/// The child must have an attachment exactly when it returns to Ready.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageChildWrite {
    Refuse,
    ReadFormat,
    Retained,
    Legacy,
}

// Rule — Reject an incomplete attachment before reading the storage format.
// The actual format selects the scoped or legacy Agent writer.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_child_write_result(status, attached, format, step)))]
pub fn image_child_write(
    status: AgentStatus,
    attached: bool,
    format: Option<bool>,
) -> ImageChildWrite {
    if attached != matches!(status, AgentStatus::Ready) {
        return ImageChildWrite::Refuse;
    }
    match format {
        None => ImageChildWrite::ReadFormat,
        Some(true) => ImageChildWrite::Retained,
        Some(false) => ImageChildWrite::Legacy,
    }
}

/// The parent coordinates and admitted receiver at terminal publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageAttachmentTarget<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub operation: &'a str,
    pub fence: u64,
    pub slot: &'a str,
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
    pub generation: u64,
}

/// The child lease and the candidate Agent after restoring its conversation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageAttachmentAgent<'a> {
    pub kind: MajorOpKind,
    pub operation: &'a str,
    pub previous: Option<u64>,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub status: AgentStatus,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
}

/// The received attachment used to build the new conversation binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageAttachmentProof<'a> {
    pub slot: &'a str,
    pub runtime: &'a str,
    pub boot: &'a str,
    pub fence: u64,
    pub operation: &'a str,
    pub conversation: &'a str,
}

// Rule — Advance the previous conversation by one, or to the new runtime
// generation if it is higher. Bind that exact value to the child and receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_attachment_result(target, agent, attachment, result)))]
pub fn image_attachment(
    target: ImageAttachmentTarget<'_>,
    agent: ImageAttachmentAgent<'_>,
    attachment: ImageAttachmentProof<'_>,
) -> Option<u64> {
    let Some(previous) = agent.previous else {
        return None;
    };
    if previous == 0 || previous == u64::MAX {
        return None;
    }
    let next = previous + 1;
    let generation = if next < target.generation {
        target.generation
    } else {
        next
    };
    if !matches!(agent.kind, MajorOpKind::UpdateSandboxImage)
        || agent.operation != target.operation
        || !matches!(agent.status, AgentStatus::Ready)
        || agent.owner != target.owner
        || agent.sandbox != target.sandbox
        || attachment.slot != target.slot
        || attachment.runtime != target.runtime
        || !matches!(target.boot, Some(boot) if boot == attachment.boot)
        || attachment.fence != target.fence
        || attachment.operation.is_empty()
        || !matches!(agent.conversation, Some(id) if id == attachment.conversation)
        || agent.generation != Some(generation)
    {
        return None;
    }
    Some(generation)
}

/// Evidence of later rollback work on a row observed by the receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RollbackFields {
    pub cause: bool,
    pub reservation: bool,
    pub dispatch: bool,
    pub source_stop: bool,
    pub target_stop: bool,
    pub anchor_launch: bool,
    pub anchor_stop: bool,
}

// Rule — Reject a forward dispatch once any rollback field has been recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures dispatch_phase_result(phase, fields, allowed)))]
pub fn dispatch_phase(phase: OpExecPhase, fields: RollbackFields) -> bool {
    matches!(phase, OpExecPhase::FencingRollback)
        || !(fields.cause
            || fields.reservation
            || fields.dispatch
            || fields.source_stop
            || fields.target_stop
            || fields.anchor_launch
            || fields.anchor_stop)
}

// Rule — A receiver needs the admitted runtime, a fresh boot and a completed installation.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures image_boot_ready_result(install_ready, restore_pending, original_boot, boot, ready)))]
pub fn image_boot_ready(
    install_ready: bool,
    restore_pending: bool,
    original_boot: Option<&str>,
    boot: &str,
) -> bool {
    install_ready
        && !restore_pending
        && !matches!(original_boot, Some(previous) if previous == boot)
}

// Rule — The chosen image leg needs a current credential. Managed material
// must remain valid strictly beyond the leg deadline in whole seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_credential_result(managed, expires, deadline, allowed)))]
pub fn image_credential(managed: bool, expires: Option<u64>, deadline: i64) -> bool {
    if !managed {
        return true;
    }
    match expires {
        Some(expires) => deadline >= 0 && expires > (deadline / 1_000) as u64,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageMarkerTarget {
    Skip,
    Read,
    Matched,
    Disagrees,
}

// Rule — A missing admitted target skips the row read. A decoded target must
// agree with the original admitted request before a failure can be recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_marker_target_result(admitted, stored, step)))]
pub fn image_marker_target(admitted: Option<&str>, stored: Option<&str>) -> ImageMarkerTarget {
    match (admitted, stored) {
        (None, _) => ImageMarkerTarget::Skip,
        (Some(_), None) => ImageMarkerTarget::Read,
        (Some(request), Some(target)) if request == target => ImageMarkerTarget::Matched,
        (Some(_), Some(_)) => ImageMarkerTarget::Disagrees,
    }
}

// Rule — Advance the rollback marker only when the new timestamp sorts
// strictly after the stored text. This is byte order, including for legacy
// timestamps with a different precision or offset.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures image_marker_clock_result(sample, stored, selected)))]
pub fn image_marker_clock<'a>(sample: &'a str, stored: &'a str) -> &'a str {
    use cma_types::content_digest::order::compare;
    match compare(sample.as_bytes(), stored.as_bytes()) {
        std::cmp::Ordering::Greater => sample,
        std::cmp::Ordering::Less | std::cmp::Ordering::Equal => stored,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageAnchorRead {
    Scope,
    Original(Option<u64>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageAnchorStep {
    Conflict,
    ReadTarget,
    Corrupt,
    ReadSandbox,
}

// Rule — Only the rollback leg reads the stored target. An absent original
// generation is corruption and precedes decoding the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_anchor_read_result(leg, read, step)))]
pub fn image_anchor_read(leg: &Option<ImageLeg>, read: ImageAnchorRead) -> ImageAnchorStep {
    match (leg, read) {
        (Some(ImageLeg::Anchor), ImageAnchorRead::Scope) => ImageAnchorStep::ReadTarget,
        (Some(ImageLeg::Anchor), ImageAnchorRead::Original(Some(_))) => {
            ImageAnchorStep::ReadSandbox
        }
        (Some(ImageLeg::Anchor), ImageAnchorRead::Original(None)) => ImageAnchorStep::Corrupt,
        _ => ImageAnchorStep::Conflict,
    }
}

// Rule — A retry must reproduce the exact stopped source and closed launch.
// The stored reservation supplies the original successor and deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures image_anchor_replay_result(stored, proposed, same)))]
pub fn image_anchor_replay(stored: AnchorReservation<'_>, proposed: AnchorReservation<'_>) -> bool {
    if stored.target.operation != proposed.target.operation
        || stored.target.origin != proposed.target.origin
        || stored.target.runtime != proposed.target.runtime
        || stored.target.target_generation != proposed.target.target_generation
        || stored.suspended_generation != proposed.suspended_generation
    {
        return false;
    }
    closed_target(stored.closed_launch, proposed.closed_launch)
}

/// One directory obligation in its original order, including the incarnation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageDirectory<'a> {
    pub home: &'a str,
    pub incarnation: &'a str,
    pub path: &'a str,
}

// Rule — A receipt can clear only the exact ordered directories that were
// dispatched, even when the batch contains no Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures image_directories_result(acknowledged, dispatched, same)))]
pub fn image_directories_match(
    acknowledged: &[ImageDirectory<'_>],
    dispatched: &[ImageDirectory<'_>],
) -> bool {
    if acknowledged.len() != dispatched.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= acknowledged.len(),
            acknowledged.len() == dispatched.len(),
            forall|i: int| 0 <= i < index ==>
                image_directory_equal(#[trigger] acknowledged[i], #[trigger] dispatched[i]),
        decreases acknowledged.len() - index,
    ))]
    while index < acknowledged.len() {
        let actual = acknowledged[index];
        let expected = dispatched[index];
        if actual.home != expected.home
            || actual.incarnation != expected.incarnation
            || actual.path != expected.path
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageDirectorySource<P> {
    Replay(P),
    ReadPending,
}

// Rule — The pinned list is authoritative, including an empty one. A
// malformed stored dispatch cannot fall through to a fresh directory read.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_directory_source_result(stored, step)))]
pub fn image_directory_source<P, E>(
    stored: Result<Option<P>, E>,
) -> Result<ImageDirectorySource<P>, E> {
    match stored {
        Ok(Some(list)) => Ok(ImageDirectorySource::Replay(list)),
        Ok(None) => Ok(ImageDirectorySource::ReadPending),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageDispatch<'a> {
    pub runtime: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
    pub digest: &'a str,
}

// Rule — Publication or replay must use the complete stored batch dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures image_dispatch_match_result(stored, used, directories_match, same)))]
pub fn image_dispatch_match(
    stored: ImageDispatch<'_>,
    used: Option<ImageDispatch<'_>>,
    directories_match: bool,
) -> bool {
    let Some(used) = used else {
        return false;
    };
    stored.runtime == used.runtime
        && stored.sandbox == used.sandbox
        && stored.generation == used.generation
        && stored.home == used.home
        && stored.boot == used.boot
        && stored.digest == used.digest
        && directories_match
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImageReplayLeg {
    pub phase: &'static str,
    pub dispatch: &'static str,
}

// Rule — Choose the original persisted phase and dispatch field together.
#[cfg_attr(verus_keep_ghost, verus_spec(leg => ensures image_replay_leg_result(rollback, leg)))]
pub fn image_replay_leg(rollback: bool) -> ImageReplayLeg {
    if rollback {
        ImageReplayLeg {
            phase: "fencing_rollback",
            dispatch: "op_image_update_anchor_dispatch",
        }
    } else {
        ImageReplayLeg {
            phase: "executing",
            dispatch: "op_image_update_target_dispatch",
        }
    }
}

// Rule — Serialize rollback evidence only when it matches this exact context.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures image_replay_proof_result(observed, selected)))]
pub fn image_replay_proof<P>(observed: Option<(P, bool)>) -> Result<Option<P>, ()> {
    match observed {
        None => Ok(None),
        Some((held, true)) => Ok(Some(held)),
        Some((_, false)) => Err(()),
    }
}

// Rule — Compare the real reconstructed parent only after publication succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => requires image_memory_parent_one_answer(completed, expected, proposed, equal), ensures image_memory_parent_result(completed, expected, proposed, equal, accepted)))]
pub fn image_memory_parent<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    completed: bool,
    expected: &'a T,
    proposed: &'a T,
    equal: F,
) -> bool {
    completed && equal(expected, proposed)
}

// Rule — A terminal write needs the exact recorded dispatch. A missing or
// different batch cannot authorize either forward or rollback publication.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures image_required_dispatch_result(stored, selected)))]
pub fn image_required_dispatch<P>(stored: Option<(P, bool)>) -> Result<P, ()> {
    match stored {
        Some((dispatch, true)) => Ok(dispatch),
        Some((_, false)) | None => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageReplayField<P> {
    Value(Option<i64>),
    Pause(Option<P>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageReplayGuard<P> {
    WholeValue,
    IntegerAndValue,
    Successor,
    ExactPause(P),
}

// Rule — A BSON Int64 needs the integer type guard as well as literal
// equality. Bind the complete successor object when the caller has its notice.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures image_replay_guard_result(field, guard)))]
pub fn image_replay_guard<P>(field: ImageReplayField<P>) -> ImageReplayGuard<P> {
    match field {
        ImageReplayField::Value(Some(_)) => ImageReplayGuard::IntegerAndValue,
        ImageReplayField::Value(None) => ImageReplayGuard::WholeValue,
        ImageReplayField::Pause(Some(pause)) => ImageReplayGuard::ExactPause(pause),
        ImageReplayField::Pause(None) => ImageReplayGuard::Successor,
    }
}

/// The original ordered service selection and the authority that granted it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageServiceGrant<'a> {
    pub services: &'a [&'a str],
    pub authorized_by: &'a str,
    pub authorized_at: &'a str,
    pub floor: u64,
}

/// The active service revision also pins the startup environment it replaced.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageServiceScope<'a> {
    pub revision: u64,
    pub services: &'a [&'a str],
    pub connection: Option<(&'a str, &'a str)>,
    pub authorized_by: &'a str,
    pub authorized_at: &'a str,
    pub floor: u64,
    pub runtime: &'a cma_sandbox_domain::runtime_binding::RuntimeBinding,
    pub runtime_services: &'a [&'a str],
}

/// Borrow the durable credential metadata. The provider rules compare the
/// tagged source and the two optional authority records on their own fields.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageCredentialLedger<'a> {
    pub reaches: &'a [&'a str],
    pub grants: &'a [ImageServiceGrant<'a>],
    pub scope: Option<ImageServiceScope<'a>>,
    pub key_generation: u64,
    pub delivered: bool,
    pub revoke_debt: &'a [(&'a str, &'a str)],
    pub sign_in: u8,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageCredentialIdentity {
    pub source: bool,
    pub current: bool,
    pub pending: bool,
}

// Rule — Reopen cannot change any credential state, including ordering,
// scope, the previous startup binding or the outstanding revocation ledger.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures image_credential_ledger_result(before, after, identity, same)))]
pub fn image_credential_ledger(
    before: ImageCredentialLedger<'_>,
    after: ImageCredentialLedger<'_>,
    identity: ImageCredentialIdentity,
) -> bool {
    use crate::receiver::native_claim_secrets_match;
    use cma_sandbox_domain::runtime_binding::same_runtime_binding;
    if !identity.source
        || !identity.current
        || !identity.pending
        || before.key_generation != after.key_generation
        || before.delivered != after.delivered
        || before.sign_in != after.sign_in
        || !native_claim_secrets_match(before.reaches, after.reaches)
        || before.grants.len() != after.grants.len()
        || before.revoke_debt.len() != after.revoke_debt.len()
    {
        return false;
    }
    match (before.scope, after.scope) {
        (None, None) => (),
        (Some(left), Some(right)) => {
            let connection = match (left.connection, right.connection) {
                (None, None) => true,
                (Some((service, id)), Some((other, other_id))) => {
                    service == other && id == other_id
                }
                _ => false,
            };
            if !connection
                || left.revision != right.revision
                || left.authorized_by != right.authorized_by
                || left.authorized_at != right.authorized_at
                || left.floor != right.floor
                || !same_runtime_binding(left.runtime, right.runtime)
                || !native_claim_secrets_match(left.services, right.services)
                || !native_claim_secrets_match(left.runtime_services, right.runtime_services)
            {
                return false;
            }
        }
        _ => return false,
    }
    let mut grant = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            grant <= before.grants.len(),
            before.grants.len() == after.grants.len(),
            forall|i: int| 0 <= i < grant ==> image_grant_equal(
                #[trigger] before.grants[i], #[trigger] after.grants[i]),
        decreases before.grants.len() - grant,
    ))]
    while grant < before.grants.len() {
        let left = before.grants[grant];
        let right = after.grants[grant];
        if left.authorized_by != right.authorized_by
            || left.authorized_at != right.authorized_at
            || left.floor != right.floor
            || !native_claim_secrets_match(left.services, right.services)
        {
            return false;
        }
        grant += 1;
    }
    let mut debt = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            debt <= before.revoke_debt.len(),
            before.revoke_debt.len() == after.revoke_debt.len(),
            forall|i: int| 0 <= i < debt ==>
                (#[trigger] before.revoke_debt[i]).0@ == (#[trigger] after.revoke_debt[i]).0@
                && before.revoke_debt[i].1@ == after.revoke_debt[i].1@,
        decreases before.revoke_debt.len() - debt,
    ))]
    while debt < before.revoke_debt.len() {
        let left = before.revoke_debt[debt];
        let right = after.revoke_debt[debt];
        if left.0 != right.0 || left.1 != right.1 {
            return false;
        }
        debt += 1;
    }
    true
}

/// Lossless variant tags from the two original error types. Payloads do not
/// participate in the worker disposition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ImageFailureOrigin {
    AdapterPromptNotWritten,
    AdapterInputAuthorityUnavailable,
    AdapterUnavailable,
    AdapterDesktopStarting,
    AdapterDesktopFailed,
    AdapterNativeClaimNotReady,
    AdapterRejected,
    AdapterInitializeWorkspaceDiscarded,
    AdapterAdmittedSandboxSpecDrift,
    AdapterNativePoolConfigurationDrift,
    AdapterNativePoolBindingUidMismatch,
    AdapterNativePoolTargetWatermarkDrift,
    AdapterNativePoolTargetSuperseded,
    AdapterNativePoolDrainUnrecordedClaim,
    AdapterNativePoolDrainAttachedMember,
    AdapterNativePoolDefinitionAbsent,
    AdapterAccessRevoked,
    AdapterStaleFence,
    AdapterSkillUpgradeRefused,
    AdapterOperationIdentityConflict,
    AdapterRuntimeLedgerHold,
    AdapterRuntimeStartupHold,
    AdapterAtCapacity,
    AdapterTransactionCleanupCapacityExhausted,
    AdapterRuntimeCapacity,
    AdapterUnsupported,
    AdapterRuntimeContractMismatch,
    AdapterRuntimeTargetStartupExited,
    StoreAccountDeletionInProgress,
    StoreCreditRestricted,
    StoreBudget,
    StoreAdmissionPaused,
    StoreSessionCapacityUnavailable,
    StoreTransactionCleanupCapacityExhausted,
    StoreNotFound,
    StoreDuplicate,
    StoreConflict,
    StoreAuthorityEnded,
    StoreCheckpointInProgress,
    StoreLifecycleBusy,
    StoreSequenceConflict,
    StoreCaptureAdvanced,
    StoreCommandOutputMismatch,
    StoreAgentLogCapacityExceeded,
    StoreLimitReached,
    StoreGlobalCapacityReached,
    StoreSandboxNotReady,
    StoreRetainedRuntimeUnverified,
    StoreWorkspaceRemovalSandboxPaused,
    StoreWorkspaceNameConflict,
    StoreWorkspaceLimitReached,
    StoreWorkspaceHasLiveAgents,
    StoreWorkspaceOriginConflict,
    StoreWorkspaceRecoveryConflict,
    StoreSandboxOriginConflict,
    StoreWorkspaceNotReady,
    StoreAgentLimitReached,
    StoreFirstMessageAttributionInvalid,
    StoreAgentCreationConflict,
    StoreInvalidPage,
    StoreInvalidTransaction,
    StoreUnavailable,
    StoreAgentMessageUpdateUnpublished,
    StoreCorrupt,
}

// Rule — Only the original stale fence, missing parent or conflict lose
// custody. The unavailable replies remain distinct from a provider refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures image_failure_origin_result(origin, failure)))]
pub fn image_failure_origin(origin: ImageFailureOrigin) -> ImageEffectFailure {
    match origin {
        ImageFailureOrigin::AdapterStaleFence => ImageEffectFailure::StaleFence,
        ImageFailureOrigin::StoreConflict => ImageEffectFailure::Conflict,
        ImageFailureOrigin::StoreNotFound => ImageEffectFailure::NotFound,
        ImageFailureOrigin::AdapterUnavailable | ImageFailureOrigin::StoreUnavailable => {
            ImageEffectFailure::Unavailable
        }
        _ => ImageEffectFailure::Refused,
    }
}

// Rule — The rightmost digest separator must leave a bounded image name
// with alphanumeric endpoints and no repeated slash. The admitted digest
// is checked by the Store's exact lowercase hexadecimal rule.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_immutable_target_result(parts, valid)))]
pub fn image_immutable_target(parts: Option<(&[u8], bool)>) -> bool {
    let Some((name, digest_valid)) = parts else {
        return false;
    };
    if !digest_valid || name.is_empty() || name.len() > 2_048 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            parts == Some((name, digest_valid)), digest_valid, index <= name.len(), 0 < name.len() <= 2_048,
            forall|i: int| 0 <= i < index ==> image_name_byte(name@, i),
        decreases name.len() - index,
    ))]
    while index < name.len() {
        let byte = name[index];
        if !byte.is_ascii_alphanumeric() {
            if index == 0 || index + 1 == name.len()
                || !matches!(byte, b'.' | b'_' | b'-' | b'/' | b':')
                || (byte == b'/' && name[index - 1] == b'/')
            {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!image_name_byte(name@, index as int));
                    assert(image_immutable_target_result(parts, index == name.len()));
                }
                return false;
            }
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageRecoveryGuard<'a> {
    pub sandbox: &'a str,
    pub fence: u64,
    pub phase: OpExecPhase,
    pub status: &'static str,
    pub comparison: &'static str,
    pub clock: &'static str,
    pub deadline: &'static str,
}

// Rule — A recovery receipt needs the original admission and the writer's
// current fence. The server must see a strictly unexpired operation deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures image_recovery_guard_result(qualified, sandbox, fence, guard)))]
pub fn image_recovery_guard(
    qualified: bool,
    sandbox: &str,
    fence: u64,
) -> Option<ImageRecoveryGuard<'_>> {
    if !qualified {
        return None;
    }
    Some(ImageRecoveryGuard {
        sandbox,
        fence,
        phase: OpExecPhase::Executing,
        status: "rotating",
        comparison: "$lt",
        clock: "$$NOW",
        deadline: "$op_lease.deadline_at_ms",
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageTerminalFailure<F> {
    Retain(F),
    Record(RollbackCause),
}

// Rule — An earlier published failure keeps its original cause. Only an
// absent failure is filled from the terminal rollback cause.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures image_terminal_failure_result(existing, cause, selected)))]
pub fn image_terminal_failure<F>(existing: Option<F>, cause: RollbackCause) -> ImageTerminalFailure<F> {
    match existing {
        Some(saved) => ImageTerminalFailure::Retain(saved),
        None => ImageTerminalFailure::Record(cause),
    }
}

// Rule — A malformed rollback image field supplies no authority. The target
// validator will refuse the same way it does for a missing field.
#[cfg_attr(verus_keep_ghost, verus_spec(image => ensures image_recorded_rollback_result(field, image)))]
pub fn image_recorded_rollback<E>(field: Result<&str, E>) -> Option<&str> {
    match field {
        Ok(image) => Some(image),
        Err(_) => None,
    }
}

// Rule — Park only the exact admitted update claim. Neither an already
// recorded rollback failure nor a malformed timestamp can advance it.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_park_failure_result(target, current, expected, recorded, time_valid, allowed)))]
pub fn image_park_failure(
    target: Option<&str>,
    current: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
    expected: &cma_sandbox_domain::lease::ActiveOpLease,
    recorded: bool,
    time_valid: bool,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    target.is_some()
        && current.renews(expected)
        && expected.renews(current)
        && !(matches!(expected.observe().phase, OpExecPhase::FencingRollback) && recorded)
        && time_valid
}

// Rule — An unclaimed Home is valid only without a pool and without native
// authority. A native attachment requires the matching retained claim.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures image_home_claim_result(expected, authority, pool, matched, accepted)))]
pub fn image_home_claim(
    expected: bool,
    authority: bool,
    pool: bool,
    matched: Option<bool>,
) -> bool {
    match (expected, authority) {
        (false, false) => !pool,
        (true, true) => matches!(matched, Some(true)),
        _ => false,
    }
}

// Rule — A failed attachment identity read cannot supply a receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(home => ensures image_home_identity_result(read, home)))]
pub fn image_home_identity<H, E>(read: Result<H, E>) -> Option<H> {
    match read {
        Ok(identity) => Some(identity),
        Err(_) => None,
    }
}

// Rule — An observed provider allocation outranks the reservation, then the retained source.
#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures image_provider_generation_result(observed, reserved, source, generation)))]
pub fn image_provider_generation(observed: Option<u64>, reserved: Option<u64>, source: u64) -> u64 {
    match (observed, reserved) {
        (Some(generation), _) | (None, Some(generation)) => generation,
        (None, None) => source,
    }
}

// Rule — A lost allocation needs an empty, stopped source. Its floor is exact until quiescence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_recovery_floor_result(generation, source, high_water, quiesced, boot, absent, conversations, allowed)))]
pub fn image_recovery_floor(
    generation: u64,
    source: u64,
    high_water: u64,
    quiesced: bool,
    boot: bool,
    absent: bool,
    conversations: usize,
) -> bool {
    !boot && absent && conversations == 0
        && generation > source && generation <= high_water
        && (quiesced || generation == high_water)
}

// Rule — The reservation must follow the exact executing Revive at the original fence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_recovery_predecessor_result(reserved, predecessor, operation, allowed)))]
pub fn image_recovery_predecessor(
    reserved: Option<&str>,
    predecessor: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
    operation: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
) -> bool {
    match (reserved, predecessor, operation) {
        (None, None, _) => true,
        (Some(id), Some(old), Some(current)) => {
            let old = old.observe();
            let current = current.observe();
            matches!(current.kind, MajorOpKind::UpdateSandboxImage)
                && matches!(old.kind, MajorOpKind::ReviveSandbox)
                && matches!(old.phase, OpExecPhase::Executing)
                && old.id == id && old.id != current.id
                && old.origin != 0 && old.fence.checked_add(1) == Some(current.origin)
        }
        _ => false,
    }
}

// Rule — Only a nonempty object is eligible for encoding. Bound the exact serialized bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_plan_size_result(fields, encoded, allowed)))]
pub fn image_plan_size(fields: Option<usize>, encoded: Option<usize>) -> bool {
    matches!(fields, Some(count) if count > 0)
        && match encoded {
            Some(bytes) => bytes <= 64 * 1024,
            None => true,
        }
}

// Rule — A required native plan must carry the exact digest of its encoded object.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_plan_digest_result(required, expected, digest, allowed)))]
pub fn image_plan_digest(required: bool, expected: &str, digest: Option<&str>) -> bool {
    required && matches!(digest, Some(observed) if expected == observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageRecoveryIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub profile: &'a str,
    pub revision: u32,
    pub digest: &'a str,
}

// Rule — Keep the exact parent, owner and recorded profile across recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures image_recovery_identity_result(recorded, current, same)))]
pub fn image_recovery_identity(
    recorded: ImageRecoveryIdentity<'_>,
    current: ImageRecoveryIdentity<'_>,
) -> bool {
    recorded.sandbox == current.sandbox && recorded.owner == current.owner
        && recorded.profile == current.profile && recorded.revision == current.revision
        && recorded.digest == current.digest
}

// Rule — Compare both sorted identity sets and the original number of submitted rows.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_history_set_result(expected, observed, submitted, allowed)))]
pub fn image_history_set(expected: &[(&str, &str)], observed: &[(&str, &str)], submitted: usize) -> bool {
    observed.len() == submitted && crate::receiver::native_claim_labels_match(expected, observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageRecoveryPin<'a> {
    pub operation: &'a str,
    pub runtime: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: Option<&'a str>,
    pub digest: &'a str,
}

// Rule — The receipt belongs to the same admitted runtime, even when the
// original boot was absent. A successful read must prove process absence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_recovery_receipt_result(admitted, receipt, absent, completed, valid)))]
pub fn image_recovery_receipt(
    admitted: ImageRecoveryPin<'_>,
    receipt: ImageRecoveryPin<'_>,
    absent: bool,
    completed: Option<u64>,
) -> bool {
    admitted.operation == receipt.operation
        && admitted.runtime == receipt.runtime
        && admitted.generation == receipt.generation
        && admitted.home == receipt.home
        && match (admitted.boot, receipt.boot) {
            (Some(a), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        }
        && admitted.digest == receipt.digest
        && absent && completed.is_some()
}

// Rule — An unpublished source with no boot must already be empty and absent.
// If a suspended binding exists, both boots must agree when both are present.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_unpublished_binding_result(pin, operation, source_generation, home, absent, count, suspended, valid)))]
pub fn image_unpublished_binding(
    pin: ImageRecoveryPin<'_>,
    operation: &str,
    source_generation: u64,
    home: &str,
    absent: bool,
    count: usize,
    suspended: Option<PublishedBinding<'_>>,
) -> bool {
    if pin.operation != operation || pin.generation != source_generation || pin.home != home
        || (pin.boot.is_none() && (!absent || count != 0))
    {
        return false;
    }
    let Some(binding) = suspended else {
        return true;
    };
    if binding.runtime != pin.runtime || binding.generation != Some(pin.generation) {
        return false;
    }
    match (pin.boot, binding.boot) {
        (Some(boot), Some(held)) => held == boot,
        _ => true,
    }
}

// Rule — Keep an unpublished suspended source until a receipt confirms completion no earlier than admission.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_recovery_progress_result(admitted, receipt, current, suspended, provision, floor, generation, booted, allowed)))]
pub fn image_recovery_progress(
    admitted: u64,
    receipt: Option<Option<u64>>,
    current: bool,
    suspended: bool,
    provision: bool,
    floor: u64,
    generation: u64,
    booted: bool,
) -> bool {
    match receipt {
        Some(completed) => matches!(completed, Some(at) if at >= admitted),
        None => !current && suspended && !provision
            && (floor == generation || (!booted && floor > generation)),
    }
}

// Rule — A terminal request is settled. A legacy rollback also needs the original idle restored parent.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures image_request_settled_result(status, active, legacy, request, settled)))]
pub fn image_request_settled(
    status: SandboxStatus,
    active: bool,
    legacy: bool,
    request: Option<(bool, bool, bool, bool)>,
) -> bool {
    match request {
        None => true,
        Some((terminal, started, failure, transition)) => {
            terminal || (legacy && matches!(status, SandboxStatus::Active | SandboxStatus::Paused)
                && !active && started && failure && !transition)
        }
    }
}

// Rule — Only a started open request on the rotating parent and with custody supplies a target.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures image_admitted_target_result(status, active, request, target)))]
pub fn image_admitted_target(
    status: SandboxStatus,
    active: bool,
    request: Option<(&str, bool)>,
) -> Option<&str> {
    match request {
        Some((target, true)) if active && matches!(status, SandboxStatus::Rotating) => Some(target),
        _ => None,
    }
}

// Rule — Only a suspended predecessor constrains a replacement. Its CRD and
// selected image persist, while generation and boot advance independently.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_resumed_binding_result(previous, target, next, valid)))]
pub fn image_resumed_binding(
    previous: Option<PublishedBinding<'_>>,
    target: Option<&str>,
    next: PublishedBinding<'_>,
) -> bool {
    let Some(previous) = previous else {
        return true;
    };
    let image = match target {
        Some(image) => image,
        None => previous.image,
    };
    let newer = match (previous.generation, next.generation) {
        (None, Some(_)) => true,
        (Some(old), Some(new)) => new > old,
        _ => false,
    };
    next.runtime == previous.runtime && next.image == image && newer
        && match (previous.boot, next.boot) {
            (None, Some(_)) => true,
            (Some(old), Some(new)) => old != new,
            _ => false,
        }
}

// Rule — A missing request does nothing. A pending request may complete
// only against the exact installed version.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_publication_target_result(request, installed, step)))]
pub fn image_publication_target<P>(
    request: Option<(&str, P)>,
    installed: Option<&str>,
) -> Result<Option<P>, ()> {
    match request {
        None => Ok(None),
        Some((target, pending)) if matches!(installed, Some(binding) if binding == target) => {
            Ok(Some(pending))
        }
        Some(_) => Err(()),
    }
}

// Rule — An admitted policy transition requires its exact journal, generation and bound boot.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_publication_policy_result(transition, observed, boot, valid)))]
pub fn image_publication_policy(
    transition: Option<(bool, u64)>,
    observed: Option<(bool, u64, &str)>,
    boot: Option<&str>,
) -> bool {
    match transition {
        None => true,
        Some((journal, generation)) => match (observed, boot) {
            (Some((actual, successor, expected)), Some(bound)) => {
                journal == actual && generation == successor && bound == expected
            }
            _ => false,
        },
    }
}

// Rule — Build the in-memory publication only from a complete admitted source.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures image_memory_source_result(target, home, binding, source)))]
pub fn image_memory_source<T, H, B>(
    target: Option<T>,
    home: Option<H>,
    binding: Option<B>,
) -> Option<(T, H, B)> {
    match (target, home, binding) {
        (Some(target), Some(home), Some(binding)) => Some((target, home, binding)),
        _ => None,
    }
}

// Rule — A receipt can be written only under the current numbered operation,
// within both live clocks and between the last parent update and this write.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_quiescence_write_result(lease, holder, fence, operation, now, updated, completed, running, suspended, provisioning, valid)))]
pub fn image_quiescence_write(
    lease: &cma_sandbox_domain::lease::ActiveOpLease,
    holder: &str,
    fence: u64,
    operation: &str,
    now: u64,
    updated: Option<u64>,
    completed: Option<u64>,
    running: bool,
    suspended: bool,
    provisioning: bool,
) -> bool {
    if now > (i64::MAX / 1000) as u64 {
        return false;
    }
    let now_ms = (now as i64) * 1000;
    let lease = lease.observe();
    matches!(lease.kind, MajorOpKind::UpdateSandboxImage)
        && matches!(lease.phase, OpExecPhase::Executing)
        && lease.owner == holder && lease.fence == fence && lease.id == operation
        && now_ms < lease.until_ms && now_ms < lease.deadline_ms
        && !running && suspended && !provisioning
        && matches!(updated, Some(at) if at <= now)
        && matches!(completed, Some(at) if at <= now)
}

// Rule — Replaying a quiescence write accepts only the same complete receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_quiescence_replay_result(exact, valid)))]
pub fn image_quiescence_replay(exact: Option<bool>) -> bool {
    !matches!(exact, Some(false))
}

// Rule — Only these provider observations use the transient recovery budget.
#[cfg_attr(verus_keep_ghost, verus_spec(transient => ensures image_recovery_retryable_result(origin, transient)))]
pub fn image_recovery_retryable(origin: ImageFailureOrigin) -> bool {
    matches!(
        origin,
        ImageFailureOrigin::AdapterNativeClaimNotReady
            | ImageFailureOrigin::AdapterRuntimeStartupHold
            | ImageFailureOrigin::AdapterUnavailable
            | ImageFailureOrigin::AdapterRuntimeCapacity
            | ImageFailureOrigin::AdapterTransactionCleanupCapacityExhausted
            | ImageFailureOrigin::AdapterAtCapacity
            | ImageFailureOrigin::AdapterInputAuthorityUnavailable
            | ImageFailureOrigin::AdapterPromptNotWritten
            | ImageFailureOrigin::AdapterRuntimeLedgerHold
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageRecoverySchedule {
    CustodyLost,
    Hold,
    Retry(u128),
}

// Rule — A conflict loses custody. A corrupt observation has three attempts,
// other faults have twelve. Scale the configured delay at most four times,
// preserving bases above five minutes and subsecond precision.
#[cfg_attr(verus_keep_ghost, verus_spec(schedule => ensures image_recovery_schedule_result(origin, attempts, base, schedule)))]
pub fn image_recovery_schedule(
    origin: ImageFailureOrigin,
    attempts: u32,
    base: u128,
) -> ImageRecoverySchedule {
    if matches!(origin, ImageFailureOrigin::StoreConflict) {
        return ImageRecoverySchedule::CustodyLost;
    }
    let budget = if matches!(origin, ImageFailureOrigin::StoreCorrupt) { 3 } else { 12 };
    if attempts >= budget {
        return ImageRecoverySchedule::Hold;
    }
    if base >= 300_000_000_000 {
        return ImageRecoverySchedule::Retry(base);
    }
    let scale = match attempts {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        _ => 16,
    };
    let delay = base * scale;
    ImageRecoverySchedule::Retry(if delay > 300_000_000_000 { 300_000_000_000 } else { delay })
}

// Rule — Only the admitted Sandbox worker with the exact unchanged lease
// may start the quiescence read. An advanced expiry alone is a different row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_quiescence_claim_result(resource, parent, sandbox, expected, current, valid)))]
pub fn image_quiescence_claim(
    resource: bool, parent: &str, sandbox: &str,
    expected: &cma_sandbox_domain::lease::ActiveOpLease,
    current: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    let claim = expected.observe();
    resource && parent == sandbox
        && matches!(claim.kind, MajorOpKind::UpdateSandboxImage)
        && matches!(claim.phase, OpExecPhase::Executing)
        && expected.renews(current) && current.renews(expected)
}

// Rule — The recovery row must belong to the operation before its proof can
// be inspected. Validation errors stay attached to that exact row.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures image_quiescence_source_result(operation, observed, selected)))]
pub fn image_quiescence_source<R>(operation: &str, observed: Option<(&str, R)>) -> Option<R> {
    match observed {
        Some((id, saved)) if id == operation => Some(saved),
        _ => None,
    }
}

// Rule — Either recorded outcome ends the request, including a failed rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures image_request_terminal_result(completed, failed, terminal)))]
pub fn image_request_terminal(completed: bool, failed: bool) -> bool {
    completed || failed
}

// Rule — Before a provider call the actual retained binding must match the
// requested runtime, Sandbox, generation and original boot.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures image_native_source_result(parent, sandbox, binding, requested, valid)))]
pub fn image_native_source(
    parent: &str,
    sandbox: &str,
    binding: PublishedBinding<'_>,
    requested: ReopenBinding<'_>,
) -> bool {
    binding.runtime == requested.runtime
        && binding.generation == Some(requested.generation)
        && matches!(binding.boot, Some(boot) if boot == requested.boot)
        && parent == sandbox
}

// Rule — A provider inspection must describe the original running runtime
// before its status can be validated on the retained Home.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures image_native_inspection_result(runtime, sandbox, generation, observed, selected)))]
pub fn image_native_inspection<S>(
    runtime: &str,
    sandbox: &str,
    generation: u64,
    observed: Option<(&str, &str, u64, bool, Option<S>)>,
) -> Option<S> {
    match observed {
        Some((handle, parent, actual, true, status))
            if handle == runtime && parent == sandbox && actual == generation => status,
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageNativeStatus {
    WrongBoot,
    Restoring,
    VerifyHome,
}

// Rule — A changed process wins over restore pending. Only a ready,
// still-current boot may trigger the second verification of original Home.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures image_native_status_result(expected, boot, pending, next)))]
pub fn image_native_status(expected: &str, boot: &str, pending: bool) -> ImageNativeStatus {
    if expected != boot {
        ImageNativeStatus::WrongBoot
    } else if pending {
        ImageNativeStatus::Restoring
    } else {
        ImageNativeStatus::VerifyHome
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageQuiescencePath<T> {
    Refuse,
    ReadParent,
    Nonexecuting,
    Booted(T),
}

// Rule — A saved receipt preempts the parent read. A current parent supplies
// either the original boot or the separate nonexecuting verification.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures image_quiescence_path_result(recorded, current, boot, path)))]
pub fn image_quiescence_path<T>(
    recorded: bool,
    current: Option<bool>,
    boot: Option<T>,
) -> ImageQuiescencePath<T> {
    match (recorded, current, boot) {
        (true, _, _) | (false, Some(false), _) => ImageQuiescencePath::Refuse,
        (false, None, _) => ImageQuiescencePath::ReadParent,
        (false, Some(true), Some(boot)) => ImageQuiescencePath::Booted(boot),
        (false, Some(true), None) => ImageQuiescencePath::Nonexecuting,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageNonexecutingStep {
    Refuse,
    ReadAgents,
    ReadParent,
    Verify,
}

// Rule — An empty, stopped proof permits the original Agent read. Only an
// empty page permits the parent recheck, which must still match.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures image_nonexecuting_verification_result(booted, absent, count, agents, parent, step)))]
pub fn image_nonexecuting_verification(
    booted: bool, absent: bool, count: usize, agents: Option<usize>, parent: Option<bool>,
) -> ImageNonexecutingStep {
    if booted || !absent || count != 0 {
        return ImageNonexecutingStep::Refuse;
    }
    match (agents, parent) {
        (None, _) => ImageNonexecutingStep::ReadAgents,
        (Some(0), None) => ImageNonexecutingStep::ReadParent,
        (Some(0), Some(true)) => ImageNonexecutingStep::Verify,
        _ => ImageNonexecutingStep::Refuse,
    }
}
