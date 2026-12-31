//! Decide which Workspace a Sandbox admits, what repeats an admission and what it does to the Sandbox.

use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Who asks for the Workspace. The origin of the Workspace and the kind of the admission have the same four values.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionKind {
    Manual,
    Profile,
    Trigger,
    Lifecycle,
}

/// The fields of a submitted Workspace that only later work may fill.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SubmittedWorkspace<'a> {
    pub origin: AdmissionKind,
    pub kind: AdmissionKind,
    pub revision: u64,
    pub unclaimed: bool,
    pub operation_fence: Option<u64>,
    pub commit: Option<&'a str>,
    pub ready_at: Option<&'a str>,
    pub failure: Option<&'a str>,
    pub removed_at: Option<&'a str>,
}

/// The identity that a repeated admission must have again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AdmittedIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub profile: &'a str,
    pub profile_revision: u32,
    pub profile_digest: &'a str,
    pub name: &'a str,
    pub path: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EarlierAdmission {
    Skip,
    Refuse,
    Read,
}

/// What a claimed lifecycle operation is compared with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LifecycleOrigin<'a> {
    pub operation: Option<&'a str>,
    pub profile_index: Option<u16>,
    /// The operation that created the Sandbox.
    pub sandbox_operation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreationCause {
    Trigger,
    Workspace,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentEffect {
    Keep,
    Revive(CreationCause),
    RecordActivity(CreationCause),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InsertFailure {
    Duplicate,
    Retry,
    Driver,
}

// Rule — Admit only a first revision that nobody has worked on, from the origin that the admission names.
#[cfg_attr(verus_keep_ghost, verus_spec(fresh => ensures fresh_admission_rule(workspace, fresh)))]
pub fn admission_is_fresh(workspace: SubmittedWorkspace<'_>) -> bool {
    workspace.origin as u8 == workspace.kind as u8
        && workspace.revision == 1
        && workspace.unclaimed
        && workspace.operation_fence.is_none()
        && workspace.commit.is_none()
        && workspace.ready_at.is_none()
        && workspace.failure.is_none()
        && workspace.removed_at.is_none()
}

// Rule — A manual admission never repeats an earlier one. Every other one looks it up by its origin and is refused without one.
#[cfg_attr(verus_keep_ghost, verus_spec(earlier => ensures earlier_admission_rule(kind, origin, earlier)))]
pub fn earlier_admission(kind: AdmissionKind, origin: AdmissionKind) -> EarlierAdmission {
    match (kind, origin) {
        (AdmissionKind::Manual, _) => EarlierAdmission::Skip,
        (_, AdmissionKind::Manual) => EarlierAdmission::Refuse,
        _ => EarlierAdmission::Read,
    }
}

// Rule — An earlier admission is repeated only for the same owner and Profile revision. A reserved Workspace needs all its reserved fields again.
#[cfg_attr(verus_keep_ghost, verus_spec(repeats => ensures repeated_admission_rule(stored, requested, reserved, repeats)))]
pub fn admission_is_repeated(
    stored: AdmittedIdentity<'_>,
    requested: AdmittedIdentity<'_>,
    reserved: Option<(&str, bool)>,
) -> bool {
    let same_profile = stored.owner == requested.owner
        && stored.profile == requested.profile
        && stored.profile_revision == requested.profile_revision
        && stored.profile_digest == requested.profile_digest;
    match reserved {
        None => same_profile,
        Some((id, same_content)) => {
            same_profile
                && same_content
                && stored.id == id
                && stored.name == requested.name
                && stored.path == requested.path
        }
    }
}

// Rule — A claimed operation admits only its own Workspace, or the first Workspace of the Sandbox that it created.
#[cfg_attr(verus_keep_ghost, verus_spec(belongs => ensures lifecycle_origin_rule(origin, operation, belongs)))]
pub fn origin_belongs_to_operation(origin: LifecycleOrigin<'_>, operation: &str) -> bool {
    match (
        origin.operation,
        origin.profile_index,
        origin.sandbox_operation,
    ) {
        (Some(own), _, _) => own == operation,
        (None, Some(0), Some(creator)) => creator == operation,
        _ => false,
    }
}

// Rule — A Trigger always uses the Profile that its launch froze. Every other origin tries the published revision first.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures published_profile_rule(origin, read)))]
pub fn published_profile_is_read(origin: AdmissionKind) -> bool {
    !matches!(origin, AdmissionKind::Trigger)
}

// Rule — A name is free only when no row holds it.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures free_name_rule(holder, free)))]
pub fn name_is_free(holder: Option<()>) -> bool {
    holder.is_none()
}

// Rule — Refuse a Workspace at the limit and report the counted ones, at most 255.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures workspace_limit_rule(live, maximum, refusal)))]
pub fn workspace_limit_refusal(live: u64, maximum: u8) -> Option<u8> {
    if live < maximum as u64 {
        None
    } else if live > u8::MAX as u64 {
        Some(u8::MAX)
    } else {
        Some(live as u8)
    }
}

// Rule — A Workspace of the Sandbox Profile leaves the Sandbox as it is. Every other one revives a Paused Sandbox and is activity for a running one.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures parent_effect_rule(kind, status, effect)))]
pub fn parent_effect(kind: AdmissionKind, status: SandboxStatus) -> ParentEffect {
    let cause = match kind {
        AdmissionKind::Profile => return ParentEffect::Keep,
        AdmissionKind::Trigger => CreationCause::Trigger,
        AdmissionKind::Manual | AdmissionKind::Lifecycle => CreationCause::Workspace,
    };
    match status {
        SandboxStatus::Paused => ParentEffect::Revive(cause),
        _ => ParentEffect::RecordActivity(cause),
    }
}

// Rule — A duplicate key is final even when the driver calls it transient. Only another transient failure is repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures insert_failure_rule(duplicate, transient, failure)))]
pub fn insert_failure(duplicate: bool, transient: bool) -> InsertFailure {
    if duplicate {
        InsertFailure::Duplicate
    } else if transient {
        InsertFailure::Retry
    } else {
        InsertFailure::Driver
    }
}

// Rule — After an unknown commit the admission counts only when its Workspace and every event that it wrote are stored.
#[cfg_attr(verus_keep_ghost, verus_spec(committed => ensures committed_admission_rule(workspace, created, revival, committed)))]
pub fn admission_is_committed(
    workspace: bool,
    created: Option<()>,
    revival: Option<Option<()>>,
) -> bool {
    workspace
        && created.is_some()
        && match revival {
            None => true,
            Some(event) => event.is_some(),
        }
}
