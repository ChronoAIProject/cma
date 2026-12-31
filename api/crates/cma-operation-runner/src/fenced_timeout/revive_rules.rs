//! Qualify the retained runtime during Revive and its rollback.

use super::{pause_rules::pause_publication_needs_current_custody, Confirmed, OperationResource};
pub use cma_sandbox_domain::home_restore_custody::revive_restore_pin;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_rules_spec.rs");

/// The boot and readiness fields from one already identity-checked status reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveBoot<'a> {
    pub id: &'a str,
    pub installation_ready: bool,
    pub restore_pending: bool,
}

// Rule — Revive needs a ready successor boot distinct from the retained boot.
// If a receiver dispatch already exists, that exact boot must still be observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_boot_result(predecessor, dispatched, observed, result),
))]
pub fn revive_boot_allowed(
    predecessor: Option<&str>,
    dispatched: Option<&str>,
    observed: ReviveBoot<'_>,
) -> bool {
    if !observed.installation_ready || observed.restore_pending {
        return false;
    }
    if let Some(predecessor) = predecessor {
        if predecessor == observed.id {
            return false;
        }
    }
    match dispatched {
        Some(dispatched) => dispatched == observed.id,
        None => true,
    }
}

// Rule — Only an unlaunched attempt with a fresh stopped predecessor may skip reading persisted dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_resume_dispatch_read_result(replay_permit, stopped_predecessor, result),
))]
pub fn revive_needs_dispatch_read(replay_permit: bool, stopped_predecessor: bool) -> bool {
    replay_permit || !stopped_predecessor
}

/// A durable dispatch can only be inspected. A fresh attempt must reserve before sending.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveResumeAction<'a, D> {
    Inspect(&'a D),
    ReserveAndResume,
}

// Rule — Replay inspects the exact persisted dispatch. Only its absence allows a new Resume.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_resume_action_result(dispatch, result)))]
pub fn revive_resume_action<D>(dispatch: &Option<D>) -> ReviveResumeAction<'_, D> {
    match dispatch {
        Some(record) => ReviveResumeAction::Inspect(record),
        None => ReviveResumeAction::ReserveAndResume,
    }
}

/// The next effect authorized by the durable Resume permit lookup during rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveRollbackAction<P> {
    Refused,
    VerifyOriginal,
    FenceResume(P),
}

// Rule — Only an applied or replayed permit lookup authorizes checking the original or fencing the exact retained Resume.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_rollback_lookup_result(lookup, result),
))]
pub fn revive_rollback_lookup<P>(lookup: Confirmed<Option<P>>) -> ReviveRollbackAction<P> {
    match lookup {
        Confirmed::Applied(None) | Confirmed::Replayed(None) => ReviveRollbackAction::VerifyOriginal,
        Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
            ReviveRollbackAction::FenceResume(permit)
        }
        Confirmed::StaleFence | Confirmed::Superseded => ReviveRollbackAction::Refused,
    }
}

/// The original stop readback determines whether rollback must also examine the attempted successor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveOriginalStop<E> {
    Verified,
    VerifyReplacement,
    Refused(E),
}

// Rule — An affirmative original stop is final. An inconclusive original permits replacement recovery only after Resume is fenced.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_original_stop_result(resume_fenced, observed, result),
))]
pub fn revive_original_stop<E>(
    resume_fenced: bool,
    observed: Result<(), E>,
) -> ReviveOriginalStop<E> {
    match observed {
        Ok(()) => ReviveOriginalStop::Verified,
        Err(error) => {
            if resume_fenced {
                ReviveOriginalStop::VerifyReplacement
            } else {
                ReviveOriginalStop::Refused(error)
            }
        }
    }
}

/// A replacement with affirmative stop evidence needs no other effect.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveReplacementStop {
    Verified,
    ReserveSuspend,
}

// Rule — Reserve Suspend only when physical suspension of the replacement could not be confirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_replacement_stop_result(observed, result)))]
pub fn revive_replacement_stop<E>(observed: Result<(), E>) -> ReviveReplacementStop {
    match observed {
        Ok(()) => ReviveReplacementStop::Verified,
        Err(_) => ReviveReplacementStop::ReserveSuspend,
    }
}

// Rule — Stop the replacement only with the exact retained Suspend permit and current placement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_replacement_suspend_result(permit, placement, result)))]
pub fn revive_replacement_suspend<P>(permit: Option<P>, placement: Option<bool>) -> Option<P> {
    match placement {
        Some(true) => permit,
        Some(false) | None => None,
    }
}

/// Borrow the exact claim and restore observations for one rollback attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackClaim<'a> {
    pub resource: &'a OperationResource,
    pub claimed_sandbox: &'a str,
    pub observed_sandbox: &'a str,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub status: SandboxStatus,
    pub generation: u64,
    pub high_water: u64,
    pub operation: &'a str,
    pub restore: Option<(&'a str, bool)>,
}

// Rule — Only this Reviving Sandbox and its current rollback generation may proceed, with no pending or matching restore pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_rollback_claim_result(claim, result)))]
pub fn revive_rollback_claim(claim: ReviveRollbackClaim<'_>) -> bool {
    if !matches!(claim.resource, OperationResource::Sandbox)
        || claim.claimed_sandbox != claim.observed_sandbox
        || !matches!(claim.kind, MajorOpKind::ReviveSandbox)
        || !matches!(claim.phase, OpExecPhase::FencingRollback)
        || !matches!(claim.status, SandboxStatus::Reviving)
        || claim.generation != claim.high_water
    {
        return false;
    }
    !revive_restore_pin(claim.restore, claim.operation)
}

// Rule — An image update can follow a confirmed publication unless its mutation explicitly has no pending update. An absent mutation observation requires checking the committed row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_image_update_followup_result(published, pending_update, result)))]
pub fn revive_continues_image_update(
    published: Confirmed<()>,
    pending_update: Option<bool>,
) -> bool {
    matches!(published, Confirmed::Applied(()) | Confirmed::Replayed(()))
        && !matches!(pending_update, Some(false))
}

/// The runtime coordinates and running tag from one provider inspection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveInspection<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub running: bool,
}

// Rule — Replay inspects a running replacement at the exact retained and dispatched handle, Sandbox and generation before reading status.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_inspection_matches_result(retained, dispatched, sandbox, generation, inspected, accepted)))]
pub fn revive_inspection_matches(
    retained: &str,
    dispatched: &str,
    sandbox: &str,
    generation: u64,
    inspected: ReviveInspection<'_>,
) -> bool {
    inspected.handle == retained
        && inspected.handle == dispatched
        && inspected.sandbox == sandbox
        && inspected.generation == generation
        && inspected.running
}

/// The forward lifecycle transition to publish under current custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ForwardPublication {
    Pause,
    Revive,
}

// Rule — Only Pause and Revive forward completions require the terminal write-time custody check.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures forward_publication_result(before, after, plan)))]
pub fn forward_publication(
    before: SandboxStatus,
    after: SandboxStatus,
) -> Option<ForwardPublication> {
    if pause_publication_needs_current_custody(before, after) {
        Some(ForwardPublication::Pause)
    } else if matches!((before, after), (SandboxStatus::Reviving, SandboxStatus::Active)) {
        Some(ForwardPublication::Revive)
    } else {
        None
    }
}

/// The complete retained runtime binding used to reconcile a confirmed stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackBinding<'a> {
    pub runtime_id: &'a str,
    pub image: &'a str,
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
    pub bound_at: &'a str,
}

/// The parent fields reread under the terminal transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackParent<'a> {
    pub status: SandboxStatus,
    pub runtime_bound: bool,
    pub updated_at: Option<u64>,
    pub binding: Option<ReviveRollbackBinding<'a>>,
    pub home: Option<&'a str>,
}

/// The retained source and the generation observed stopped by this operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackSource<'a> {
    pub binding: ReviveRollbackBinding<'a>,
    pub home: &'a str,
    pub stopped_generation: u64,
    pub attempt_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveRollbackPublication {
    KeepSource,
    AdvanceSource(u64),
}

// Rule — With the exact retained parent and a current event time, retain the stopped
// predecessor or advance the source to the exact stopped replacement generation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures revive_rollback_publication_result(parent, source, at, plan),
))]
pub fn revive_rollback_publication(
    parent: ReviveRollbackParent<'_>,
    source: ReviveRollbackSource<'_>,
    at: Option<u64>,
) -> Option<ReviveRollbackPublication> {
    let (Some(binding), Some(home), Some(updated_at), Some(at)) =
        (parent.binding, parent.home, parent.updated_at, at)
    else {
        return None;
    };
    let boot_matches = match (binding.boot, source.binding.boot) {
        (Some(current), Some(expected)) => current == expected,
        (None, None) => true,
        _ => false,
    };
    if !matches!(parent.status, SandboxStatus::Reviving)
        || parent.runtime_bound
        || at < updated_at
        || home != source.home
        || binding.runtime_id != source.binding.runtime_id
        || binding.image != source.binding.image
        || !boot_matches
        || binding.generation != source.binding.generation
        || binding.bound_at != source.binding.bound_at
    {
        return None;
    }
    if binding.generation == Some(source.stopped_generation) {
        Some(ReviveRollbackPublication::KeepSource)
    } else if source.stopped_generation == source.attempt_generation {
        Some(ReviveRollbackPublication::AdvanceSource(
            source.stopped_generation,
        ))
    } else {
        None
    }
}
