//! Decide which provider permit of one image update may be reserved, replayed or refreshed.

use super::image_update_permit::ImageUpdateEffect;
use super::phase_write_rules::PhaseResult;
use crate::retained_provider_readback::rules::{PermitAction, ProviderPermit};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("image_update_permit_rules_spec.rs");

/// The target that the row admitted for one image update.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmittedTarget<'a> {
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub generation: u64,
    pub target_image: &'a str,
    pub original_image: &'a str,
    pub original_runtime: &'a str,
}

/// The numbered operation that uses the target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UpdateOperation<'a> {
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub generation: u64,
}

/// Rule — The target belongs to this operation, its first fence and its generation, keeps the recorded rollback image and names an immutable image.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires immutable.requires((target.target_image,)), one_result_of(immutable, target.target_image),
    ensures target_admitted_rule(target, operation, rollback_image, immutable, admitted)
))]
pub fn target_admitted(
    target: &AdmittedTarget<'_>,
    operation: &UpdateOperation<'_>,
    rollback_image: Option<&str>,
    immutable: impl FnOnce(&str) -> bool,
) -> bool {
    let keeps_image = match rollback_image {
        Some(image) => image == target.original_image,
        None => false,
    };
    target.generation == operation.generation
        && target.operation_id == operation.operation_id
        && target.origin_fence == operation.origin_fence
        && keeps_image
        && immutable(target.target_image)
}

/// The recovery that a Sandbox without a published runtime still carries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OpenRecovery<'a> {
    pub operation_id: &'a str,
    pub source_generation: u64,
}

/// Rule — An open recovery must be valid, belong to this operation and keep the original runtime. It then names the provider's generation. Without one the original runtime names it.
#[cfg_attr(verus_keep_ghost, verus_spec(generation =>
    requires recovery is Some ==> valid.requires(()) && one_late(valid) && keeps_original.requires(()) && one_late(keeps_original),
    ensures source_generation_rule(recovery, operation_id, original, valid, keeps_original, generation)
))]
pub fn source_generation(
    recovery: Option<OpenRecovery<'_>>,
    operation_id: &str,
    original: Option<u64>,
    valid: impl FnOnce() -> bool,
    keeps_original: impl FnOnce() -> bool,
) -> Option<u64> {
    let Some(recovery) = recovery else {
        return original;
    };
    if valid() && recovery.operation_id == operation_id && keeps_original() {
        Some(recovery.source_generation)
    } else {
        None
    }
}

/// The recorded end of the target runtime, with the launch permit that was closed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TargetFinality<'a, L> {
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub runtime_id: &'a str,
    pub target_generation: u64,
    pub suspended_generation: u64,
    pub closed_launch: Option<&'a L>,
}

/// Rule — The end of the target names its operation, runtime and generation. Only a closed launch lets the target itself be the suspended one. The recorded launch is compared last and must be the closed one.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires target_finality_named(finality, target, source_generation) ==> recorded.requires(()) && one_late(recorded),
        finality.closed_launch is Some ==> (forall|stored: &L| #[trigger] same.requires((stored, finality.closed_launch->0)))
            && (forall|stored: &L| #[trigger] one_comparison(same, stored, finality.closed_launch->0)),
    ensures target_finality_rule(finality, target, source_generation, recorded, same, admitted)
))]
pub fn target_finality_admitted<L, E>(
    finality: &TargetFinality<'_, L>,
    target: &AdmittedTarget<'_>,
    source_generation: u64,
    recorded: impl FnOnce() -> Result<Option<L>, E>,
    same: impl FnOnce(&L, &L) -> bool,
) -> Result<bool, E> {
    if finality.operation_id != target.operation_id
        || finality.origin_fence != target.origin_fence
        || finality.runtime_id != target.original_runtime
        || finality.target_generation != target.generation
        || !((finality.suspended_generation == target.generation
            && finality.closed_launch.is_some())
            || finality.suspended_generation == source_generation)
    {
        return Ok(false);
    }
    match (recorded(), finality.closed_launch) {
        (Err(error), _) => Err(error),
        (Ok(None), None) => Ok(true),
        (Ok(Some(recorded)), Some(closed)) => Ok(same(&recorded, closed)),
        _ => Ok(false),
    }
}

/// Rule — Two launch permits are the same only in all six stored fields.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_launch_rule(recorded, closed, same)))]
pub fn same_launch(recorded: &ProviderPermit<'_>, closed: &ProviderPermit<'_>) -> bool {
    let same_action = matches!(
        (&recorded.action, &closed.action),
        (PermitAction::Suspend, PermitAction::Suspend)
            | (PermitAction::Resume, PermitAction::Resume)
    );
    recorded.operation_id == closed.operation_id
        && same_action
        && recorded.runtime_id == closed.runtime_id
        && recorded.generation == closed.generation
        && recorded.controller_uid == closed.controller_uid
        && recorded.resource_version == closed.resource_version
}

/// Rule — A return repeats only with the complete end that it recorded. Both name the same closed launch, or neither names one.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires stored.closed_launch is Some && proposed.closed_launch is Some
        ==> launch.requires((stored.closed_launch->0, proposed.closed_launch->0)) && one_comparison(launch, stored.closed_launch->0, proposed.closed_launch->0),
    ensures same_target_end_rule(stored, proposed, launch, same)
))]
pub fn same_target_end<L>(
    stored: &TargetFinality<'_, L>,
    proposed: &TargetFinality<'_, L>,
    launch: impl FnOnce(&L, &L) -> bool,
) -> bool {
    if stored.operation_id != proposed.operation_id
        || stored.origin_fence != proposed.origin_fence
        || stored.runtime_id != proposed.runtime_id
        || stored.target_generation != proposed.target_generation
        || stored.suspended_generation != proposed.suspended_generation
    {
        return false;
    }
    match (stored.closed_launch, proposed.closed_launch) {
        (None, None) => true,
        (Some(stored), Some(proposed)) => launch(stored, proposed),
        _ => false,
    }
}

/// The reserved return to the original image.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RollbackLeg {
    pub generation: u64,
    pub deadline_at_ms: i64,
}

/// Rule — The rollback leg takes the generation after the target and has a deadline. Only then is the end of the target judged.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires rollback_leg_answers(leg, target_generation, finality),
    ensures rollback_leg_rule(leg, target_generation, finality, admitted)
))]
pub fn rollback_leg_admitted<E>(
    leg: RollbackLeg,
    target_generation: u64,
    finality: impl FnOnce() -> Result<bool, E>,
) -> Result<bool, E> {
    if target_generation == u64::MAX
        || leg.generation != target_generation + 1
        || leg.deadline_at_ms <= 0
    {
        Ok(false)
    } else {
        finality()
    }
}

/// The two generations that a reserved rollback leg fixes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RollbackGenerations {
    pub suspended: u64,
    pub leg: u64,
}

/// Rule — An effect on the original runtime carries the provider's own generation and the target's effect the target's. The return starts from the suspended generation and ends its own. Without a reserved return it has none.
#[cfg_attr(verus_keep_ghost, verus_spec(generation =>
    requires !(effect is SuspendTarget || effect is StartAnchor || effect is SuspendAnchor) ==> source.requires(()) && one_late(source),
    ensures permit_generation_rule(effect, target_generation, rollback, source, generation)
))]
pub fn permit_generation<E>(
    effect: ImageUpdateEffect,
    target_generation: u64,
    rollback: Option<RollbackGenerations>,
    source: impl FnOnce() -> Result<u64, E>,
) -> Result<Option<u64>, E> {
    match (effect, rollback) {
        (
            ImageUpdateEffect::SuspendOriginal
            | ImageUpdateEffect::SuspendRollbackSource
            | ImageUpdateEffect::StartTarget,
            _,
        ) => match source() {
            Ok(generation) => Ok(Some(generation)),
            Err(error) => Err(error),
        },
        (ImageUpdateEffect::SuspendTarget, _) => Ok(Some(target_generation)),
        (ImageUpdateEffect::StartAnchor, Some(rollback)) => Ok(Some(rollback.suspended)),
        (ImageUpdateEffect::SuspendAnchor, Some(rollback)) => Ok(Some(rollback.leg)),
        (ImageUpdateEffect::StartAnchor | ImageUpdateEffect::SuspendAnchor, None) => Ok(None),
    }
}

/// The provider version that a resume replaces.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PolicyPredecessor<'a> {
    pub uid: &'a str,
    pub resource_version: &'a str,
    pub generation: u64,
    pub home_identity: &'a str,
    pub image: &'a str,
}

/// What the permit and the admitted target say about that version.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedPredecessor<'a> {
    pub uid: &'a str,
    pub resource_version: &'a str,
    pub generation: u64,
}

/// Rule — A suspend replaces no version. A resume names exactly the version of its permit, on the attached Home and with the image of its generation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires predecessor is Some && action is Resume ==> home.requires(()) && one_text(home),
    ensures permit_predecessor_rule(action, predecessor, expected, target, home, matches)
))]
pub fn permit_predecessor_matches<E>(
    action: PermitAction,
    predecessor: Option<&PolicyPredecessor<'_>>,
    expected: &ExpectedPredecessor<'_>,
    target: &AdmittedTarget<'_>,
    home: impl FnOnce() -> Result<String, E>,
) -> Result<bool, E> {
    match (predecessor, action) {
        (None, PermitAction::Suspend) => Ok(true),
        (Some(source), PermitAction::Resume) => {
            let home = match home() {
                Ok(home) => home,
                Err(error) => return Err(error),
            };
            let image = if expected.generation == target.generation {
                target.target_image
            } else {
                target.original_image
            };
            Ok(source.uid == expected.uid
                && source.resource_version == expected.resource_version
                && source.generation == expected.generation
                && source.home_identity == home.as_str()
                && source.image == image)
        }
        _ => Ok(false),
    }
}

/// What one request may do with the permit that the row stores.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PermitStep<'a, P> {
    /// Return the stored permit.
    Replay,
    /// Refuse the request.
    Supersede,
    /// Report that no permit is stored.
    Absent,
    /// Store this first permit.
    Reserve(&'a P),
    /// Judge this permit in the place of the stored one.
    Refresh(&'a P),
    /// Refuse a refresh without a proposal.
    Unproposed,
}

/// Rule — A stored permit is replayed to a reader and to its own proposal and never replaced by another one. Only a refresh of exactly the stored permit may go on.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires
        stored is Some && refreshing is None && proposed is Some ==> same.requires((proposed->0, stored->0)) && one_comparison(same, proposed->0, stored->0),
        stored is Some && refreshing is Some ==> same.requires((stored->0, refreshing->0)) && one_comparison(same, stored->0, refreshing->0),
    ensures permit_step_rule(stored, refreshing, proposed, same, step)
))]
pub fn permit_step<'a, P>(
    stored: Option<&P>,
    refreshing: Option<&P>,
    proposed: Option<&'a P>,
    same: impl FnOnce(&P, &P) -> bool,
) -> PermitStep<'a, P> {
    match (stored, refreshing, proposed) {
        (Some(_), None, None) => PermitStep::Replay,
        (Some(stored), None, Some(proposed)) => {
            if same(proposed, stored) {
                PermitStep::Replay
            } else {
                PermitStep::Supersede
            }
        }
        (None, None, None) => PermitStep::Absent,
        (None, None, Some(proposed)) => PermitStep::Reserve(proposed),
        (Some(stored), Some(prior), proposed) => {
            if !same(stored, prior) {
                return PermitStep::Supersede;
            }
            match proposed {
                Some(proposed) => PermitStep::Refresh(proposed),
                None => PermitStep::Unproposed,
            }
        }
        (None, Some(_), _) => PermitStep::Supersede,
    }
}

/// An open recovery whose receiver has no boot and is known to be quiet.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryQuiet<B, Q> {
    pub boot: Option<B>,
    pub quiescence: Option<Q>,
}

/// Rule — The suspend of the target may be refreshed until its return begins. The suspend of the original may be refreshed only for a quiet recovery without a runtime or boot, until the next start. No other permit is refreshed.
#[cfg_attr(verus_keep_ghost, verus_spec(later => ensures refresh_later_fields_rule(effect, runtime, recovery, later)))]
pub fn refresh_later_fields<R, B, Q>(
    effect: ImageUpdateEffect,
    runtime: Option<R>,
    recovery: Option<RecoveryQuiet<B, Q>>,
) -> Option<[&'static str; 2]> {
    match effect {
        ImageUpdateEffect::SuspendTarget => {
            Some(["op_image_update_rollback", "op_image_update_start_anchor"])
        }
        ImageUpdateEffect::SuspendOriginal | ImageUpdateEffect::SuspendRollbackSource => {
            let quiet = match recovery {
                Some(recovery) => {
                    runtime.is_none() && recovery.boot.is_none() && recovery.quiescence.is_some()
                }
                None => false,
            };
            if quiet {
                Some([
                    "op_image_update_start_target",
                    "op_image_update_start_anchor",
                ])
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Rule — A later step has begun when one of its two fields is stored, whatever that field holds.
#[cfg_attr(verus_keep_ghost, verus_spec(begun => ensures later_step_begun_rule(fields, begun)))]
pub fn later_step_begun<T>(fields: [Option<T>; 2]) -> bool {
    fields[0].is_some() || fields[1].is_some()
}

/// What a refresh of the stored permit does.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshStep {
    Supersede,
    Replay,
    Replace,
}

/// Rule — A later step ends every refresh before the proposal is judged. A valid proposal that changes nothing is a replay.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires
        refresh_step_answers(later_step, validate, unchanged),
    ensures refresh_step_rule(later_step, validate, unchanged, step)
))]
pub fn refresh_step<E>(
    later_step: impl FnOnce() -> bool,
    validate: impl FnOnce() -> Result<(), E>,
    unchanged: impl FnOnce() -> bool,
) -> Result<RefreshStep, E> {
    if later_step() {
        return Ok(RefreshStep::Supersede);
    }
    if let Err(error) = validate() {
        return Err(error);
    }
    if unchanged() {
        Ok(RefreshStep::Replay)
    } else {
        Ok(RefreshStep::Replace)
    }
}

/// Rule — Only a confirmed commit lets its writer use the permit. After any other result a later read must confirm what is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(usable => ensures permit_usable_rule(commit, usable)))]
pub fn permit_usable(commit: PhaseResult) -> bool {
    matches!(commit, PhaseResult::Committed)
}
