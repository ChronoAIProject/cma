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
pub enum ParentEffect<C> {
    Keep,
    Revive(C),
    RecordActivity(C),
}

/// The Workspace that the creation of a Sandbox reserved, with both complete Profiles.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReservedWorkspace<'a, P> {
    pub id: &'a str,
    pub stored: &'a P,
    pub requested: &'a P,
}

/// The next step for the Profile of an admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileCheck {
    Accepted,
    ReadPublished,
    RequireFrozen,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InsertFailure {
    Duplicate,
    Retry,
    Driver,
}

// Rule — Every origin and every admission has exactly one kind. The one that is none of the three is manual.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures admission_kind_rule(profile, trigger, lifecycle, kind)))]
pub fn kind_of(profile: bool, trigger: bool, lifecycle: bool) -> AdmissionKind {
    if profile {
        AdmissionKind::Profile
    } else if trigger {
        AdmissionKind::Trigger
    } else if lifecycle {
        AdmissionKind::Lifecycle
    } else {
        AdmissionKind::Manual
    }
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

// Rule — An earlier admission is repeated only for the same owner and Profile revision. A reserved Workspace needs all its reserved fields and its complete Profile again.
#[cfg_attr(verus_keep_ghost, verus_spec(repeats =>
    requires reserved_profile_answers(stored, requested, reserved, same_profile),
    ensures repeated_admission_rule(stored, requested, reserved, same_profile, repeats),
))]
pub fn admission_is_repeated<'a, P, F: Fn(&'a P, &'a P) -> bool>(
    stored: AdmittedIdentity<'_>,
    requested: AdmittedIdentity<'_>,
    reserved: Option<ReservedWorkspace<'a, P>>,
    same_profile: F,
) -> bool {
    let same_revision = stored.owner == requested.owner
        && stored.profile == requested.profile
        && stored.profile_revision == requested.profile_revision
        && stored.profile_digest == requested.profile_digest;
    match reserved {
        None => same_revision,
        Some(reserved) => {
            same_revision
                && stored.id == reserved.id
                && stored.name == requested.name
                && stored.path == requested.path
                && same_profile(reserved.stored, reserved.requested)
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

// Rule — Without a catalogue the Profile is accepted as it is. With one, only a published revision goes without the frozen Profile, and a Trigger never asks for it.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures profile_check_rule(catalogue, origin, published, next)))]
pub fn profile_check(
    catalogue: bool,
    origin: AdmissionKind,
    published: Option<bool>,
) -> ProfileCheck {
    if !catalogue {
        ProfileCheck::Accepted
    } else if !published_profile_is_read(origin) {
        ProfileCheck::RequireFrozen
    } else {
        match published {
            None => ProfileCheck::ReadPublished,
            Some(true) => ProfileCheck::Accepted,
            Some(false) => ProfileCheck::RequireFrozen,
        }
    }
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

// Rule — A Workspace of the Sandbox Profile leaves the Sandbox as it is. Every other one revives a Paused Sandbox and is activity for a running one, with the cause of a Trigger or of a Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures parent_effect_rule(kind, status, by_trigger, by_workspace, effect)))]
pub fn parent_effect<C>(
    kind: AdmissionKind,
    status: SandboxStatus,
    by_trigger: C,
    by_workspace: C,
) -> ParentEffect<C> {
    let cause = match kind {
        AdmissionKind::Profile => return ParentEffect::Keep,
        AdmissionKind::Trigger => by_trigger,
        AdmissionKind::Manual | AdmissionKind::Lifecycle => by_workspace,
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

// Rule — A stored Workspace is the expected one only when the complete aggregates are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    requires stored_workspace_answers(stored, expected, equal),
    ensures stored_workspace_rule(stored, expected, equal, found),
))]
pub fn stored_workspace_is_exact<'a, W, F: Fn(&'a W, &'a W) -> bool>(
    stored: Option<&'a W>,
    expected: &'a W,
    equal: F,
) -> bool {
    match stored {
        Some(stored) => equal(stored, expected),
        None => false,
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommittedWorkspace<W> {
    Existing(W),
    Created { workspace: W, revived: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceNotice {
    Sandbox,
    Workspace,
}

// Rule — A replay returns its Workspace without a notice. A creation announces its Workspace, after announcing its Sandbox if it revived that Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures committed_workspace_notice_rule(receipt, result)))]
pub fn committed_workspace_notices<W>(
    receipt: CommittedWorkspace<W>,
) -> (W, bool, [Option<WorkspaceNotice>; 2]) {
    match receipt {
        CommittedWorkspace::Existing(workspace) => (workspace, false, [None, None]),
        CommittedWorkspace::Created { workspace, revived } => {
            let first = if revived {
                Some(WorkspaceNotice::Sandbox)
            } else {
                None
            };
            (workspace, true, [first, Some(WorkspaceNotice::Workspace)])
        }
    }
}
