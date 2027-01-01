//! Decide whether a stored Pause, Revive, image update or retirement stopped a runtime, and what replaced it.
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

use crate::{
    agent_control_lineage::rules::stored_text,
    agent_log_segments::startup_failure::projection::rules::{digest_recorded, StoredDigest},
    agent_log_storage::legacy_proof::rules::same_digest,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One runtime as a Sandbox is bound to it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct BoundRuntime<'a> {
    pub runtime: &'a str,
    pub version: &'a str,
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
}

/// The end of an operation as the row of its Sandbox keeps it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredEnd<'a> {
    pub phase: Option<&'a str>,
    pub fence: Option<u64>,
    pub digest: Option<&'a [u8]>,
}

/// The operation that put another runtime in the place of the one before.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replacement {
    Revive,
    ImageUpdate,
}

/// The replaced runtime and the dispatch of a Revive as the row keeps them.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredRevive<'a> {
    pub operation: Option<&'a str>,
    pub fence: Option<u64>,
    pub version: &'a str,
    pub runtime: Option<&'a str>,
    pub boot: Option<&'a str>,
    pub payload: Option<&'a [u8]>,
    pub receipt: Option<&'a [u8]>,
}

/// The target that an image update was admitted for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct UpdateTarget<'a> {
    pub operation: &'a str,
    pub request: &'a str,
    pub origin: u64,
    pub generation: u64,
    pub image: &'a str,
    pub original: &'a str,
}

/// The result of an image update as the row keeps it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct UpdateResult<'a> {
    pub operation: Option<&'a str>,
    pub request: Option<&'a str>,
    pub origin: Option<u64>,
    pub fence: Option<u64>,
    pub generation: Option<u64>,
    pub runtime: Option<&'a str>,
    pub boot: Option<&'a str>,
    pub actual: Option<&'a str>,
    pub target: Option<&'a str>,
    pub original: Option<&'a str>,
    pub rollback: Option<bool>,
    pub receipt: Option<&'a [u8]>,
}

/// An operation that a retirement ended, and the retirement that recorded it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SealedOperation<'a> {
    pub operation: &'a str,
    pub fence: u64,
    pub retire_operation: &'a str,
    pub retire_fence: u64,
}

/// The place of the operation that replaced a runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplacementHolder {
    Current,
    Sealed,
}

/// The place of the operation that stopped a runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseHolder {
    Current,
    Sealed,
    FailedRevive,
}

/// The end of a Pause: its fence, its digest and the digest of its receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PauseEnd<'a> {
    pub fence: u64,
    pub digest: &'a [u8],
    pub receipt: &'a [u8],
}

/// A binding beside the digest that its Pause receipt has.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReceiptBinding<'a> {
    pub binding: BoundRuntime<'a>,
    pub receipt: Option<&'a [u8]>,
}

/// The binding that a Pause stopped.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoppedBinding {
    Suspended,
    Kept,
}

/// The Sandbox and the Home that a Pause left.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PausedHome<'a> {
    pub sandbox: &'a str,
    pub home: &'a str,
}

/// A Sandbox that is or was retired, and whether its seal is readable.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetiredParent<'a> {
    pub status: SandboxStatus,
    pub sealed: bool,
    pub high_water: u64,
    pub runtime: Option<BoundRuntime<'a>>,
    pub suspended: Option<BoundRuntime<'a>>,
}

// Rule — A stored digest counts only with 64 hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures receiver_pause_digest_rule(digest, valid)))]
pub fn full_digest(digest: Option<&[u8]>) -> bool {
    match digest {
        Some(digest) => digest_recorded(StoredDigest::Text(digest)),
        None => false,
    }
}

// Rule — A runtime was replaced only by an executing Revive or image update whose end is stored under its own fence.
#[cfg_attr(verus_keep_ghost, verus_spec(replacement => ensures receiver_pause_replacement_rule(lease, end, replacement)))]
pub fn replacement_kind(lease: &LeaseObservation<'_>, end: &StoredEnd<'_>) -> Option<Replacement> {
    let ended = matches!(lease.phase, OpExecPhase::Executing)
        && stored_text(end.phase, "executing")
        && end.fence == Some(lease.fence)
        && full_digest(end.digest);
    match lease.kind {
        MajorOpKind::ReviveSandbox if ended => Some(Replacement::Revive),
        MajorOpKind::UpdateSandboxImage if ended => Some(Replacement::ImageUpdate),
        _ => None,
    }
}

// Rule — A successor is the same runtime with another boot and the highest generation of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(replaced => ensures receiver_pause_successor_rule(original, successor, high_water, replaced)))]
pub fn runtime_replaced(
    original: &BoundRuntime<'_>,
    successor: &BoundRuntime<'_>,
    high_water: u64,
) -> bool {
    let restarted = match (original.boot, successor.boot) {
        (Some(before), Some(after)) => !before.is_empty() && !after.is_empty() && after != before,
        _ => false,
    };
    let newer = match (original.generation, successor.generation) {
        (Some(before), Some(after)) => before > 0 && after > before && after == high_water,
        _ => false,
    };
    restarted && newer && successor.runtime == original.runtime
}

// Rule — A Revive counts only with the runtime it replaced, its dispatch for the running boot, and both digests.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures receiver_pause_revive_rule(lease, stored, successor, recorded)))]
pub fn revive_recorded(
    lease: &LeaseObservation<'_>,
    stored: &StoredRevive<'_>,
    successor: &BoundRuntime<'_>,
) -> bool {
    let started = match successor.boot {
        Some(boot) => stored_text(stored.boot, boot),
        None => false,
    };
    stored_text(stored.operation, lease.id)
        && stored.fence == Some(lease.fence)
        && successor.version == stored.version
        && stored_text(stored.runtime, successor.runtime)
        && started
        && full_digest(stored.receipt)
        && full_digest(stored.payload)
}

// Rule — An image update counts only when its target and its result both name the operation, the request and the running runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures receiver_pause_update_rule(lease, target, result, successor, recorded)))]
pub fn update_recorded(
    lease: &LeaseObservation<'_>,
    target: &UpdateTarget<'_>,
    result: &UpdateResult<'_>,
    successor: &BoundRuntime<'_>,
) -> bool {
    let started = match (successor.generation, successor.boot) {
        (Some(generation), Some(boot)) => {
            target.generation == generation
                && result.generation == Some(generation)
                && stored_text(result.boot, boot)
        }
        _ => false,
    };
    let admitted = target.operation == lease.id
        && target.origin == lease.origin
        && target.image == successor.version;
    let same_operation = stored_text(result.operation, lease.id)
        && stored_text(result.request, target.request)
        && result.origin == Some(target.origin)
        && result.fence == Some(lease.fence);
    let same_images = stored_text(result.actual, successor.version)
        && stored_text(result.target, target.image)
        && stored_text(result.original, target.original);
    started
        && admitted
        && same_operation
        && same_images
        && stored_text(result.runtime, successor.runtime)
        && result.rollback == Some(false)
        && full_digest(result.receipt)
}

// Rule — An active Sandbox names its replacement itself, and a retiring one keeps it in the seal of the retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(holder => ensures receiver_pause_active_rule(status, holder)))]
pub fn replacement_holder(status: SandboxStatus) -> Option<ReplacementHolder> {
    match status {
        SandboxStatus::Active => Some(ReplacementHolder::Current),
        SandboxStatus::Retiring => Some(ReplacementHolder::Sealed),
        _ => None,
    }
}

// Rule — A paused Sandbox names its Pause itself unless a Revive failed after it, and a retiring one keeps it in the seal.
#[cfg_attr(verus_keep_ghost, verus_spec(holder => ensures receiver_pause_paused_rule(status, kind, holder)))]
pub fn pause_holder(status: SandboxStatus, kind: MajorOpKind) -> Option<PauseHolder> {
    match (status, kind) {
        (SandboxStatus::Paused, MajorOpKind::ReviveSandbox) => Some(PauseHolder::FailedRevive),
        (SandboxStatus::Paused, _) => Some(PauseHolder::Current),
        (SandboxStatus::Retiring, _) => Some(PauseHolder::Sealed),
        _ => None,
    }
}

// Rule — A retirement proves an earlier operation only when it is the sealed retirement and the operation is another one before it.
#[cfg_attr(verus_keep_ghost, verus_spec(sealed => ensures receiver_pause_seal_rule(ended, operation, fence, sealed)))]
pub fn sealed_before(ended: &SealedOperation<'_>, operation: &str, fence: u64) -> bool {
    ended.retire_operation == operation
        && ended.retire_fence == fence
        && ended.operation != operation
        && ended.fence < fence
}

// Rule — A retirement proves a named Pause before it only when the stored end is the one that its seal keeps.
#[cfg_attr(verus_keep_ghost, verus_spec(sealed => ensures receiver_pause_end_rule(pause, kept, stored, operation, fence, sealed)))]
pub fn pause_sealed(
    pause: &SealedOperation<'_>,
    kept: &PauseEnd<'_>,
    stored: &PauseEnd<'_>,
    operation: &str,
    fence: u64,
) -> bool {
    sealed_before(pause, operation, fence)
        && !pause.operation.is_empty()
        && kept.fence == stored.fence
        && same_digest(kept.digest, stored.digest)
        && same_digest(kept.receipt, stored.receipt)
}

// Rule — A failed Revive names its cause only after its rollback is stored under its own fence on a paused Sandbox without a runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures receiver_pause_failure_rule(lease, status, running, end, cause, failure)))]
pub fn revive_failure(
    lease: &LeaseObservation<'_>,
    status: SandboxStatus,
    running: bool,
    end: &StoredEnd<'_>,
    cause: Option<&str>,
) -> Option<(u64, &'static str)> {
    let ended = matches!(status, SandboxStatus::Paused)
        && !running
        && matches!(lease.kind, MajorOpKind::ReviveSandbox)
        && matches!(lease.phase, OpExecPhase::FencingRollback)
        && stored_text(end.phase, "fencing_rollback")
        && end.fence == Some(lease.fence)
        && full_digest(end.digest);
    if !ended {
        None
    } else if stored_text(cause, "deadline") {
        Some((lease.fence, "sandbox_revive_timeout"))
    } else if stored_text(cause, "effect_refused") {
        Some((lease.fence, "runtime_unavailable"))
    } else {
        None
    }
}

// Rule — A failed Revive left the suspended runtime stopped only when it still has its image and is the source of the kept Home.
#[cfg_attr(verus_keep_ghost, verus_spec(stopped => ensures receiver_pause_rollback_rule(suspended, runtime, image, home, high_water, stopped)))]
pub fn rolled_back_generation(
    suspended: &BoundRuntime<'_>,
    runtime: &str,
    image: Option<&str>,
    home: u64,
    high_water: u64,
) -> Option<u64> {
    match suspended.generation {
        Some(generation)
            if generation > 0
                && generation == home
                && generation <= high_water
                && suspended.runtime == runtime
                && stored_text(image, suspended.version) =>
        {
            Some(generation)
        }
        _ => None,
    }
}

// Rule — A Pause is stored only with its phase and its end on a Sandbox without a runtime, and its receipt names the suspended binding.
#[cfg_attr(verus_keep_ghost, verus_spec(paused => ensures receiver_pause_stored_rule(end, running, suspended, runtime, boot, receipt, paused)))]
pub fn pause_recorded(
    end: &StoredEnd<'_>,
    running: bool,
    suspended: &ReceiptBinding<'_>,
    runtime: &str,
    boot: &str,
    receipt: Option<&[u8]>,
) -> bool {
    let receipted = match (receipt, suspended.receipt) {
        (Some(stored), Some(computed)) => same_digest(stored, computed),
        _ => false,
    };
    receipted
        && stored_text(end.phase, "executing")
        && !running
        && suspended.binding.runtime == runtime
        && stored_text(suspended.binding.boot, boot)
        && end.fence.is_some()
        && full_digest(end.digest)
}

// Rule — A Pause is the operation of this lease only under its name and while it executes at the fence of its end.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures receiver_pause_lease_rule(lease, operation, fence, held)))]
pub fn pause_held(lease: &LeaseObservation<'_>, operation: &str, fence: u64) -> bool {
    matches!(lease.kind, MajorOpKind::PauseSandbox)
        && matches!(lease.phase, OpExecPhase::Executing)
        && lease.fence == fence
        && !lease.id.is_empty()
        && operation == lease.id
}

// Rule — A Pause stopped this runtime only when it was bound to it under a generation that is not zero.
#[cfg_attr(verus_keep_ghost, verus_spec(stopped => ensures receiver_pause_generation_rule(binding, runtime, stopped)))]
pub fn paused_generation(binding: &BoundRuntime<'_>, runtime: &str) -> Option<u64> {
    match binding.generation {
        Some(generation) if generation > 0 && binding.runtime == runtime => Some(generation),
        _ => None,
    }
}

// Rule — A runtime was started only with a generation that is not zero and with a named boot.
#[cfg_attr(verus_keep_ghost, verus_spec(started => ensures receiver_pause_start_rule(binding, started)))]
pub fn started_runtime<'a>(binding: &BoundRuntime<'a>) -> Option<(u64, &'a str)> {
    match (binding.generation, binding.boot) {
        (Some(generation), Some(boot)) if generation > 0 && !boot.is_empty() => {
            Some((generation, boot))
        }
        _ => None,
    }
}

// Rule — A binding is the paused one only with the same generation and boot, and with the digest of the stored receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures receiver_pause_binding_rule(generation, boot, receipt, bound, named)))]
pub fn pause_names(
    generation: u64,
    boot: &str,
    receipt: &[u8],
    bound: &ReceiptBinding<'_>,
) -> bool {
    let receipted = match bound.receipt {
        Some(computed) => same_digest(computed, receipt),
        None => false,
    };
    receipted
        && bound.binding.generation == Some(generation)
        && stored_text(bound.binding.boot, boot)
}

// Rule — A Revive follows its kept Pause only when this Pause held the preceding lease and stopped exactly the replaced binding.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures receiver_pause_ended_rule(lease, operation, fence, generation, boot, receipt, bound, ended)))]
pub fn pause_ended(
    lease: &LeaseObservation<'_>,
    operation: &str,
    fence: u64,
    generation: u64,
    boot: &str,
    receipt: &[u8],
    bound: &ReceiptBinding<'_>,
) -> bool {
    pause_held(lease, operation, fence) && pause_names(generation, boot, receipt, bound)
}

// Rule — The stopped binding is the suspended one, or the kept one after the same runtime was started and suspended again.
#[cfg_attr(verus_keep_ghost, verus_spec(stopped => ensures receiver_pause_stopped_rule(generation, boot, receipt, suspended, kept, stopped)))]
pub fn stopped_binding(
    generation: u64,
    boot: &str,
    receipt: &[u8],
    suspended: &ReceiptBinding<'_>,
    kept: Option<&ReceiptBinding<'_>>,
) -> Option<StoppedBinding> {
    if pause_names(generation, boot, receipt, suspended) {
        return Some(StoppedBinding::Suspended);
    }
    let later = match suspended.binding.generation {
        Some(current) => current > generation,
        None => false,
    };
    match kept {
        Some(kept)
            if later
                && kept.binding.runtime == suspended.binding.runtime
                && pause_names(generation, boot, receipt, kept) =>
        {
            Some(StoppedBinding::Kept)
        }
        _ => None,
    }
}

// Rule — A Pause is before a Revive only as another named operation with a lower fence that is set, and with both digests.
#[cfg_attr(verus_keep_ghost, verus_spec(earlier => ensures receiver_pause_order_rule(pause, end, revive, fence, earlier)))]
pub fn pause_precedes(pause: &str, end: &PauseEnd<'_>, revive: &str, fence: u64) -> bool {
    !pause.is_empty()
        && !revive.is_empty()
        && pause != revive
        && end.fence > 0
        && end.fence < fence
        && full_digest(Some(end.digest))
        && full_digest(Some(end.receipt))
}

// Rule — A Pause is the predecessor of its Sandbox only with a full digest, its stopped binding and the same kept Home.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures receiver_pause_predecessor_rule(end, pause, sandbox, home, stopped, same)))]
pub fn pause_kept(
    end: &PauseEnd<'_>,
    pause: &PausedHome<'_>,
    sandbox: &str,
    home: Option<&str>,
    stopped: Option<StoppedBinding>,
) -> bool {
    full_digest(Some(end.digest))
        && pause.sandbox == sandbox
        && stored_text(home, pause.home)
        && stopped.is_some()
}

// Rule — A Pause comes before a Revive only with its kept Home and while the lease is its own operation at the fence of its end.
#[cfg_attr(verus_keep_ghost, verus_spec(before => ensures receiver_pause_before_rule(end, pause, sandbox, home, stopped, lease, operation, before)))]
pub fn pause_before(
    end: &PauseEnd<'_>,
    pause: &PausedHome<'_>,
    sandbox: &str,
    home: Option<&str>,
    stopped: Option<StoppedBinding>,
    lease: &LeaseObservation<'_>,
    operation: &str,
) -> bool {
    pause_kept(end, pause, sandbox, home, stopped) && pause_held(lease, operation, end.fence)
}

// Rule — A stopped generation covers a captured one only when the captured one is set and not later.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures receiver_pause_cover_rule(stopped, captured, covered)))]
pub fn covered_generation(stopped: Option<u64>, captured: u64) -> Option<u64> {
    match stopped {
        Some(stopped) if captured > 0 && captured <= stopped => Some(stopped),
        _ => None,
    }
}

// Rule — A binding covers a captured generation only of its own runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(covers => ensures receiver_pause_reach_rule(binding, runtime, captured, covers)))]
pub fn binding_covers(binding: Option<BoundRuntime<'_>>, runtime: &str, captured: u64) -> bool {
    match binding {
        Some(binding) => {
            binding.runtime == runtime && covered_generation(binding.generation, captured).is_some()
        }
        None => false,
    }
}

// Rule — A sealed retirement ends every captured runtime that it knows, and an unknown one only when nothing native is left to name it.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures receiver_pause_retired_rule(parent, homes, runtime, captured, ended)))]
pub fn runtime_retired(
    parent: &RetiredParent<'_>,
    homes: &[Option<&str>],
    runtime: &str,
    captured: u64,
) -> bool {
    let covered = parent.sealed
        && matches!(
            parent.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        )
        && captured > 0
        && captured <= parent.high_water;
    if !covered {
        return false;
    }
    if binding_covers(parent.runtime, runtime, captured)
        || binding_covers(parent.suspended, runtime, captured)
    {
        return true;
    }
    let mut native = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= homes.len(), parent.sealed, 0 < captured <= parent.high_water,
            parent.status is Retiring || parent.status is Retired,
            native == exists |i: int| 0 <= i < index && (#[trigger] homes@[i]) is Some,
            forall |i: int| 0 <= i < index ==> !crate::agent_control_lineage::rules::lineage_text_rule(#[trigger] homes@[i], runtime, true),
        decreases homes.len() - index,
    ))]
    while index < homes.len() {
        let home = homes[index];
        if stored_text(home, runtime) {
            return true;
        }
        native = native || home.is_some();
        index += 1;
    }
    matches!(parent.status, SandboxStatus::Retired)
        && parent.runtime.is_none()
        && parent.suspended.is_none()
        && !native
}
