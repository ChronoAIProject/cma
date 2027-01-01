//! Decide which request may start an image update, and on which terms.

use super::image_update_admission::rules::AdmissionFence;
use super::image_update_followup_rules::{followup_owner_epoch, followup_target, StoredOwnerEpoch};
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_sandbox_domain::admission::{
    classify_request, AdmissionDecision, AdmissionRequest, AdmissionState,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("image_update_request_rules_spec.rs");

/// The names of an image update that starts with a Revive of the original image.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UpdateNames<'a> {
    pub request_id: &'a str,
    pub first_leg_id: &'a str,
    pub original_image: &'a str,
    pub target_image: &'a str,
}

/// Rule — The request and its Revive have two names. The original and the target are two different immutable images.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    requires forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
    ensures update_names_rule(names, immutable, complete)
))]
pub fn update_names_complete(names: UpdateNames<'_>, immutable: impl Fn(&str) -> bool) -> bool {
    !names.request_id.is_empty()
        && !names.first_leg_id.is_empty()
        && names.request_id != names.first_leg_id
        && names.original_image != names.target_image
        && immutable(names.original_image)
        && immutable(names.target_image)
}

/// Rule — A stored request is read only with complete names and the fence of its Revive.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
    ensures stored_intent_rule(names, first_leg_fence, immutable, admitted)
))]
pub fn stored_intent_admitted(
    names: UpdateNames<'_>,
    first_leg_fence: i64,
    immutable: impl Fn(&str) -> bool,
) -> bool {
    first_leg_fence > 0 && update_names_complete(names, immutable)
}

/// The names of a request before the Sandbox names its original image.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PausedRequest<'a> {
    pub request_id: &'a str,
    pub first_leg_id: &'a str,
    pub target_image: &'a str,
}

/// Rule — A Paused Sandbox starts an image update only from the image of its retained runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
    ensures paused_update_rule(status, request, original_image, immutable, admitted)
))]
pub fn paused_update_admitted(
    status: SandboxStatus,
    request: PausedRequest<'_>,
    original_image: Option<&str>,
    immutable: impl Fn(&str) -> bool,
) -> bool {
    match (status, original_image) {
        (SandboxStatus::Paused, Some(original_image)) => update_names_complete(
            UpdateNames {
                request_id: request.request_id,
                first_leg_id: request.first_leg_id,
                original_image,
                target_image: request.target_image,
            },
            immutable,
        ),
        _ => false,
    }
}

/// Rule — A request without an owner epoch writes only to a row without one. Every other request needs its own epoch in the row.
#[cfg_attr(verus_keep_ghost, verus_spec(expected => ensures row_epoch_rule(epoch, expected)))]
pub fn row_epoch(epoch: i64) -> Option<i64> {
    if epoch == 0 {
        None
    } else {
        Some(epoch)
    }
}

/// How a write of the stored request ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentWrite {
    Stored,
    Conflict,
    Busy,
}

/// Rule — Only an applied write stores the request. A stale fence is a conflict, and a row with other work is busy.
#[cfg_attr(verus_keep_ghost, verus_spec(written => ensures intent_write_rule(outcome, written)))]
pub fn intent_write(outcome: TransitionOutcome) -> IntentWrite {
    match outcome {
        TransitionOutcome::Applied => IntentWrite::Stored,
        TransitionOutcome::StaleFence => IntentWrite::Conflict,
        TransitionOutcome::Superseded => IntentWrite::Busy,
    }
}

/// What the write does with one field of the maintenance evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceWrite<V> {
    Store(V),
    Remove,
}

/// Rule — A field that the evidence does not have is removed from the row and never stored empty.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures evidence_write_rule(field, write)))]
pub fn evidence_write<V>(field: Option<V>) -> EvidenceWrite<V> {
    match field {
        Some(value) => EvidenceWrite::Store(value),
        None => EvidenceWrite::Remove,
    }
}

/// Rule — Only a Rotating Sandbox takes the recovery of its Home from the evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(carried => ensures carried_recovery_rule(status, carried)))]
pub fn carries_home_recovery(status: SandboxStatus) -> bool {
    matches!(status, SandboxStatus::Rotating)
}

/// Rule — Only an Active Sandbox with a recorded target continues its update, and only after a Revive. Without a target there is nothing to do.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures open_followup_rule(status, pending, operation, target)))]
pub fn open_followup(
    status: SandboxStatus,
    pending: Option<&str>,
    operation: Option<MajorOpKind>,
) -> Result<Option<&str>, ()> {
    match (followup_target(status, pending), operation) {
        (None, _) => Ok(None),
        (Some(target), Some(MajorOpKind::ReviveSandbox)) => Ok(Some(target)),
        (Some(_), _) => Err(()),
    }
}

/// The Sandbox that the transaction read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedSandbox<'a, S, L, C> {
    pub sandbox: &'a S,
    pub status: SandboxStatus,
    pub operation: Option<&'a L>,
    pub pending_credential: Option<&'a C>,
}

/// The request to update an Active Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ActiveRequest<'a> {
    pub request_id: &'a str,
    pub operation_id: &'a str,
    pub target_image: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub admitted_at_ms: i64,
}

/// Rule — An update starts only from the unchanged Active Sandbox without an operation or an open credential. The request must be complete and name an immutable image.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires same.requires((observed.sandbox, expected)), one_comparison(same, observed.sandbox, expected),
        immutable.requires((request.target_image,)), one_judgement(immutable, request.target_image),
    ensures active_update_rule(observed, expected, request, same, immutable, admitted)
))]
pub fn active_update_admitted<S, L, C>(
    observed: &ObservedSandbox<'_, S, L, C>,
    expected: &S,
    request: ActiveRequest<'_>,
    same: impl FnOnce(&S, &S) -> bool,
    immutable: impl FnOnce(&str) -> bool,
) -> bool {
    let classified = classify_request(
        AdmissionState {
            sandbox: observed.status,
            in_flight_update_target: None,
            has_working_agent: false,
        },
        AdmissionRequest::Update {
            target_image: request.target_image,
        },
    );
    matches!(observed.status, SandboxStatus::Active)
        && matches!(classified, AdmissionDecision::Admit)
        && observed.operation.is_none()
        && observed.pending_credential.is_none()
        && !request.request_id.is_empty()
        && !request.operation_id.is_empty()
        && !request.owner_member.is_empty()
        && request.admitted_at_ms > 0
        && request.owner_epoch != 0
        && same(observed.sandbox, expected)
        && immutable(request.target_image)
}

/// Rule — The row must still hold the owner epoch of the request. A row without one has the first.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures owner_epoch_rule(stored, requested, current)))]
pub fn owner_epoch_is_current(stored: StoredOwnerEpoch, requested: u64) -> bool {
    match followup_owner_epoch(stored) {
        Some(epoch) => epoch == requested,
        None => false,
    }
}

/// The runtime that the update replaces.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OriginalRuntime<'a> {
    pub runtime_id: &'a str,
    pub boot_id: Option<&'a str>,
    pub generation: Option<u64>,
    pub image: &'a str,
}

/// Rule — The replaced runtime is named, booted and numbered. It runs an immutable image that is not the target.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires runtime matches Some(runtime) ==> immutable.requires((runtime.image,)) && one_judgement(immutable, runtime.image),
    ensures original_runtime_rule(runtime, target_image, immutable, admitted)
))]
pub fn original_runtime_admitted(
    runtime: Option<OriginalRuntime<'_>>,
    target_image: &str,
    immutable: impl FnOnce(&str) -> bool,
) -> bool {
    match runtime {
        Some(OriginalRuntime {
            runtime_id,
            boot_id: Some(boot_id),
            generation: Some(generation),
            image,
        }) => {
            !runtime_id.is_empty()
                && !boot_id.is_empty()
                && generation > 0
                && image != target_image
                && immutable(image)
        }
        _ => false,
    }
}

/// The Revive that the row records as published.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublishedRevive<'a> {
    pub kind: MajorOpKind,
    pub operation_id: &'a str,
    pub fence: i64,
    pub committed_phase: Option<&'a str>,
    pub result_fence: Option<i64>,
}

/// The request that continues after the Revive.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ContinuedRequest<'a> {
    pub recorded_target: &'a str,
    pub request_id: &'a str,
    pub operation_id: &'a str,
    pub target_image: &'a str,
    /// The operation that this Revive derives for its follow-up.
    pub derived_operation_id: &'a str,
    /// The image of the runtime that the Revive published.
    pub running_image: &'a str,
}

/// Rule — Without a recorded target a request continues directly. A recorded target is always compared, and the comparison receives exactly that target.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires recorded_target matches Some(target) ==> stored_request.requires((target,)) && one_comparison_of(stored_request, target),
    ensures direct_or_followup_rule(recorded_target, stored_request, admitted)
))]
pub fn direct_or_followup<'a, E>(
    recorded_target: Option<&'a str>,
    stored_request: impl FnOnce(&'a str) -> Result<bool, E>,
) -> Result<bool, E> {
    match recorded_target {
        None => Ok(true),
        Some(target) => stored_request(target),
    }
}

/// Rule — A stored request continues only as itself, after its own Revive has published the original image. The first fence of the Revive is compared last.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires origin_fence.requires(()), one_fence(origin_fence),
    ensures followup_continues_rule(intent, first_leg_fence, revive, request, origin_fence, admitted)
))]
pub fn followup_continues<E>(
    intent: UpdateNames<'_>,
    first_leg_fence: i64,
    revive: PublishedRevive<'_>,
    request: ContinuedRequest<'_>,
    origin_fence: impl FnOnce() -> Result<i64, E>,
) -> Result<bool, E> {
    let executed = match revive.committed_phase {
        Some(phase) => phase == "executing",
        None => false,
    };
    let own_result = match revive.result_fence {
        Some(fence) => fence == revive.fence,
        None => false,
    };
    if request.recorded_target == request.target_image
        && intent.target_image == request.recorded_target
        && intent.original_image == request.running_image
        && intent.request_id == request.request_id
        && matches!(revive.kind, MajorOpKind::ReviveSandbox)
        && revive.operation_id == intent.first_leg_id
        && executed
        && own_result
        && request.operation_id == request.derived_operation_id
    {
        match origin_fence() {
            Ok(fence) => Ok(fence == first_leg_fence),
            Err(error) => Err(error),
        }
    } else {
        Ok(false)
    }
}

/// The Home that the update keeps.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct KeptHome<'a, R> {
    pub released: bool,
    pub receipt: Option<&'a R>,
    pub claim_uid: Option<&'a str>,
    pub claim_version: Option<&'a str>,
}

/// Rule — An update needs a bound Home that is not released, with a claim that names its object and version.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures kept_home_rule(home, held)))]
pub fn home_is_kept<R>(home: Option<KeptHome<'_, R>>) -> bool {
    match home {
        Some(KeptHome {
            released: false,
            receipt: Some(_),
            claim_uid: Some(uid),
            claim_version: Some(version),
        }) => !uid.is_empty() && !version.is_empty(),
        _ => false,
    }
}

/// Rule — The target takes the generation after every one that this Sandbox has used.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures target_generation_rule(high_water, original, next)))]
pub fn target_generation(high_water: u64, original: Option<u64>) -> Option<u64> {
    let used = match original {
        Some(generation) if generation > high_water => generation,
        _ => high_water,
    };
    if used == u64::MAX {
        None
    } else {
        Some(used + 1)
    }
}

/// The request that the Sandbox itself keeps about its software.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct KeptRequest<'a, F> {
    pub target_version: &'a str,
    pub completed_at: Option<&'a str>,
    pub failed_at: Option<&'a str>,
    pub failure: Option<&'a F>,
}

/// What the admission does with the kept request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptRequestStep {
    /// Leave it as it is.
    Keep,
    /// Record the start of this update.
    Start,
    /// Refuse the update.
    Refuse,
}

/// Rule — A continued update starts the kept request for the same target. One that has already ended or failed refuses it.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures kept_request_rule(recorded_target, target_image, kept, step)))]
pub fn kept_request_step<F>(
    recorded_target: Option<&str>,
    target_image: &str,
    kept: Option<KeptRequest<'_, F>>,
) -> KeptRequestStep {
    let (Some(recorded_target), Some(kept)) = (recorded_target, kept) else {
        return KeptRequestStep::Keep;
    };
    if recorded_target != target_image || kept.target_version != target_image {
        KeptRequestStep::Keep
    } else if kept.completed_at.is_some() || kept.failed_at.is_some() || kept.failure.is_some() {
        KeptRequestStep::Refuse
    } else {
        KeptRequestStep::Start
    }
}

/// Rule — The admission reads the fence of the row with its three answers unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures admission_fence_rule(check, fence)))]
pub fn admission_fence(check: FenceCheck) -> AdmissionFence {
    match check {
        FenceCheck::Current => AdmissionFence::Current,
        FenceCheck::StaleFence => AdmissionFence::Stale,
        FenceCheck::Superseded => AdmissionFence::Superseded,
    }
}
