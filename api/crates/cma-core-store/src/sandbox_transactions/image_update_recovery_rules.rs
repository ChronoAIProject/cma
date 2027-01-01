//! Decide the recovery and the return of one image update.

use cma_operation_runner::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("image_update_recovery_rules_spec.rs");

/// The operation that records the end of an unpublished source.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QuiescenceOperation<'a> {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub sandbox_id: &'a str,
    pub origin_fence: u64,
}

/// Rule — Only the executing image update that the Sandbox still names records the end of its source.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures quiescence_admitted_rule(operation, sandbox_id, incumbent_fence, admitted)))]
pub fn quiescence_admitted(
    operation: &QuiescenceOperation<'_>,
    sandbox_id: &str,
    incumbent_fence: Option<u64>,
) -> bool {
    let incumbent = match incumbent_fence {
        Some(fence) => fence == operation.origin_fence,
        None => false,
    };
    sandbox_id == operation.sandbox_id
        && matches!(operation.kind, MajorOpKind::UpdateSandboxImage)
        && matches!(operation.phase, OpExecPhase::Executing)
        && incumbent
}

/// Rule — An image update works at the provider only for the claim of its own Sandbox, before any controller exists.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures unpublished_claim_rule(kind, target, sandbox_id, claim)))]
pub fn unpublished_claim<'a>(
    kind: MajorOpKind,
    target: &'a QuiescenceTarget,
    sandbox_id: &str,
) -> Option<&'a ProviderObjectVersion> {
    match (kind, target) {
        (
            MajorOpKind::UpdateSandboxImage,
            QuiescenceTarget::Allocation {
                allocation_id,
                claim: Some(claim),
                controller: None,
            },
        ) => {
            if allocation_id.as_str() == sandbox_id {
                Some(claim)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// One recorded claim of the native pool.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecordedClaim<'a, R> {
    pub uid: &'a str,
    pub request: &'a R,
    pub name: &'a str,
    pub sandbox_name: Option<&'a str>,
}

/// What the row records about a source that never became public.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UnpublishedSource<'a, R> {
    pub recovery_operation: &'a str,
    pub has_runtime: bool,
    pub claim: RecordedClaim<'a, R>,
    pub claim_version: &'a str,
    pub authority: RecordedClaim<'a, R>,
}

/// Rule — An unpublished source is open to its own update only with a valid recovery, without a runtime, and while the claim of the operation, of the Home and of its receipt are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires
        source is Some ==> valid.requires(()) && one_late(valid) && keeps_original.requires(()) && one_late(keeps_original)
            && same_home.requires(()) && one_late(same_home),
        source matches Some(source) ==> same_request.requires((source.claim.request, source.authority.request))
            && one_comparison(same_request, source.claim.request, source.authority.request),
    ensures unpublished_source_rule(source, operation_id, claim, valid, keeps_original, same_request, same_home, admitted)
))]
pub fn unpublished_source_admitted<R>(
    source: Option<&UnpublishedSource<'_, R>>,
    operation_id: &str,
    claim: &ProviderObjectVersion,
    valid: impl FnOnce() -> bool,
    keeps_original: impl FnOnce() -> bool,
    same_request: impl FnOnce(&R, &R) -> bool,
    same_home: impl FnOnce() -> bool,
) -> bool {
    let Some(source) = source else {
        return false;
    };
    let same_sandbox = match (source.claim.sandbox_name, source.authority.sandbox_name) {
        (Some(claimed), Some(recorded)) => claimed == recorded,
        (None, None) => true,
        _ => false,
    };
    source.recovery_operation == operation_id
        && !source.has_runtime
        && claim.uid.as_str() != ""
        && claim.resource_version.as_str() != ""
        && source.claim.uid == claim.uid.as_str()
        && source.claim_version == claim.resource_version.as_str()
        && source.claim.uid == source.authority.uid
        && source.claim.name == source.authority.name
        && same_sandbox
        && same_request(source.claim.request, source.authority.request)
        && valid()
        && keeps_original()
        && same_home()
}

/// Why the recorded return was not read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnRefusal<E> {
    LostOriginal,
    Unread(E),
}

/// Rule — The return is read only while the target still names its original generation, whatever that generation is. Without one the target is corrupt, even when no return is recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(returned =>
    requires original_generation is Some ==> read.requires(()) && one_late(read),
    ensures return_original_rule(original_generation, read, returned)
))]
pub fn return_with_original<T, E>(
    original_generation: Option<u64>,
    read: impl FnOnce() -> Result<T, E>,
) -> Result<T, ReturnRefusal<E>> {
    if original_generation.is_none() {
        return Err(ReturnRefusal::LostOriginal);
    }
    match read() {
        Ok(leg) => Ok(leg),
        Err(error) => Err(ReturnRefusal::Unread(error)),
    }
}

/// Rule — Only the rollback of an image update has a return to the original image.
#[cfg_attr(verus_keep_ghost, verus_spec(returns => ensures returns_image_rule(kind, phase, returns)))]
pub fn returns_image(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(kind, MajorOpKind::UpdateSandboxImage) && matches!(phase, OpExecPhase::FencingRollback)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_WINDOW_MS: i64 = 60_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CLEANUP_RESERVE_MS: i64 = 15_000;

/// Rule — The return ends after 60 seconds, or 15 seconds before the update does when that is earlier. Without a positive clock and deadline there is no return.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures anchor_deadline_rule(now_ms, lease_deadline_at_ms, deadline)))]
pub fn anchor_rollback_deadline_ms(now_ms: i64, lease_deadline_at_ms: i64) -> Option<i64> {
    if now_ms <= 0 || lease_deadline_at_ms <= 0 || now_ms > i64::MAX - MAX_WINDOW_MS {
        return None;
    }
    let leg = now_ms + MAX_WINDOW_MS;
    let reserved = lease_deadline_at_ms - CLEANUP_RESERVE_MS;
    let budget = if reserved < 1 { 1 } else { reserved };
    Some(if budget < leg { budget } else { leg })
}

/// Rule — The original image returns only in the rollback of its update and with the proof that the target has ended. The proof is compared only in that rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires image_return_answers(kind, phase, target_ended),
    ensures image_return_rule(kind, phase, target_ended, admitted)
))]
pub fn image_return_admitted(
    kind: MajorOpKind,
    phase: OpExecPhase,
    target_ended: impl FnOnce() -> bool,
) -> bool {
    returns_image(kind, phase) && target_ended()
}
