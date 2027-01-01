//! Decide whether one Sandbox save follows its stored row and which other steps it takes.

use super::operator_retirement_rules::CredentialOwner;
use crate::sandbox_storage::agent_operation::rules::revive_admission_time;
use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("sandbox_save_rules_spec.rs");

/// Rule — A save stores exactly the revision after the expected one.
#[cfg_attr(verus_keep_ghost, verus_spec(follows => ensures revision_follows_rule(expected, saved, follows)))]
pub fn revision_follows(expected: u64, saved: u64) -> bool {
    expected < u64::MAX && saved == expected + 1
}

/// Why no row was read for a save.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingRow {
    OtherSchema,
    Absent,
}

/// Rule — A row that exists in another schema is a conflict. Only an absent row is not found.
#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures missing_row_rule(exists, missing)))]
pub fn missing_row(exists: bool) -> MissingRow {
    if exists {
        MissingRow::OtherSchema
    } else {
        MissingRow::Absent
    }
}

/// The part of a Sandbox that no save may change, with its revision.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SavedRow<'a, I, M> {
    pub revision: u64,
    pub image_origin: &'a I,
    pub machine_image: &'a M,
}

/// Rule — A save replaces exactly the expected revision and keeps the origin of the image and the machine image of the Trigger.
#[cfg_attr(verus_keep_ghost, verus_spec(expected =>
    requires
        current.revision == expected_revision ==> same_origin.requires((current.image_origin, next.image_origin))
            && one_comparison(same_origin, current.image_origin, next.image_origin)
            && same_machine.requires((current.machine_image, next.machine_image))
            && one_comparison(same_machine, current.machine_image, next.machine_image),
    ensures row_is_expected_rule(current, next, expected_revision, same_origin, same_machine, expected)
))]
pub fn row_is_expected<I, M>(
    current: &SavedRow<'_, I, M>,
    next: &SavedRow<'_, I, M>,
    expected_revision: u64,
    same_origin: impl FnOnce(&I, &I) -> bool,
    same_machine: impl FnOnce(&M, &M) -> bool,
) -> bool {
    current.revision == expected_revision
        && same_origin(current.image_origin, next.image_origin)
        && same_machine(current.machine_image, next.machine_image)
}

/// Rule — A changed update request is saved only under the fence of the released runtime of a managed lane. The proof of a command replaces that fence.
#[cfg_attr(verus_keep_ghost, verus_spec(fenced =>
    requires command is None ==> same.requires((current, next)) && one_comparison(same, current, next),
    ensures release_to_fence_rule(command, current, next, same, release, lane, fenced)
))]
pub fn release_to_fence<C, Q, R, L>(
    command: Option<C>,
    current: Q,
    next: Q,
    same: impl FnOnce(Q, Q) -> bool,
    release: Option<R>,
    lane: Option<L>,
) -> Option<(R, L)> {
    if command.is_some() || same(current, next) {
        return None;
    }
    match (release, lane) {
        (Some(release), Some(lane)) => Some((release, lane)),
        _ => None,
    }
}

/// Rule — The proof of a command stages its Revive only when the Sandbox moves from Paused to Reviving.
#[cfg_attr(verus_keep_ghost, verus_spec(staged => ensures staged_revive_rule(command, current, next, staged)))]
pub fn staged_revive<C>(
    command: Option<C>,
    current: SandboxStatus,
    next: SandboxStatus,
) -> Option<C> {
    match (current, next) {
        (SandboxStatus::Paused, SandboxStatus::Reviving) => command,
        _ => None,
    }
}

/// Rule — Only a failed Sandbox of a Trigger that provisions again repairs its launch.
#[cfg_attr(verus_keep_ghost, verus_spec(repaired => ensures repaired_launch_rule(current, next, launch, repaired)))]
pub fn repaired_launch<'a>(
    current: SandboxStatus,
    next: SandboxStatus,
    launch: Option<&'a str>,
) -> Option<&'a str> {
    match (current, next) {
        (SandboxStatus::Failed, SandboxStatus::Provisioning) => launch,
        _ => None,
    }
}

/// The lease and the event with which a repair is saved.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RepairClaim<'a> {
    /// The status change that the event records.
    pub change: Option<(SandboxStatus, SandboxStatus)>,
    pub owner_member: &'a str,
    pub operation_id: &'a str,
    /// The operation that the stored row and its launch derive.
    pub derived_operation_id: &'a str,
}

/// Rule — A repair is the change from Failed to Provisioning, by the member that owns the Sandbox now, under the derived operation. The member is read only for that change.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires claim.change == Some((SandboxStatus::Failed, SandboxStatus::Provisioning)) ==> member.requires(()) && one_text(member),
    ensures repair_admitted_rule(claim, member, admitted)
))]
pub fn repair_admitted<E>(
    claim: RepairClaim<'_>,
    member: impl FnOnce() -> Result<String, E>,
) -> Result<bool, E> {
    match claim.change {
        Some((SandboxStatus::Failed, SandboxStatus::Provisioning)) => match member() {
            Ok(member) => Ok(claim.owner_member == member.as_str()
                && claim.operation_id == claim.derived_operation_id),
            Err(error) => Err(error),
        },
        _ => Ok(false),
    }
}

/// Rule — The saved Sandbox is exactly the repaired successor of the stored one. A row that cannot be repaired has none.
#[cfg_attr(verus_keep_ghost, verus_spec(follows =>
    requires repaired matches Some(repaired) ==> same.requires((repaired, next)) && one_comparison(same, repaired, next),
    ensures repair_follows_rule(repaired, next, same, follows)
))]
pub fn repair_follows<S>(
    repaired: Option<&S>,
    next: &S,
    same: impl FnOnce(&S, &S) -> bool,
) -> bool {
    match repaired {
        Some(repaired) => same(repaired, next),
        None => false,
    }
}

/// The guard that a repaired launch places before its credential is issued.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepairGuard<L> {
    NotIssued,
    Refused,
    Placed { lease: L, admitted_at_ms: i64 },
}

/// Rule — Only a managed credential is issued again, and only under a guard of the current lease at its admission time. Without that lease, or with a time outside the stored width, the repair is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures repair_guard_rule(owner, lease, lease_ms, guard)))]
pub fn repair_guard<L>(
    owner: CredentialOwner,
    lease: Option<(L, i64)>,
    lease_ms: u128,
) -> RepairGuard<L> {
    match owner {
        CredentialOwner::Provided | CredentialOwner::Binding => return RepairGuard::NotIssued,
        CredentialOwner::Managed | CredentialOwner::ManagedConnection => {}
    }
    let Some((lease, lease_until_ms)) = lease else {
        return RepairGuard::Refused;
    };
    match revive_admission_time(lease_until_ms, lease_ms) {
        Some(admitted_at_ms) => RepairGuard::Placed {
            lease,
            admitted_at_ms,
        },
        None => RepairGuard::Refused,
    }
}

/// How a refused write of the row is reported.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveFailure {
    Duplicate,
    Driver,
}

/// Rule — A taken unique key is a duplicate. Every other failure stays with the driver, so that the caller decides on a retry.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures save_failure_rule(duplicate_key, failure)))]
pub fn save_failure(duplicate_key: bool) -> SaveFailure {
    if duplicate_key {
        SaveFailure::Duplicate
    } else {
        SaveFailure::Driver
    }
}
