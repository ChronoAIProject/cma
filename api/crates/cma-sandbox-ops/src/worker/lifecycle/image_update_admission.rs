//! Admit the numbered image-update leg and classify its exact refusal.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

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
