//! Decisions at the indexed authority table and its historical admission boundary.
use crate::admission::Descendants;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("indexed_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    Present,
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope<'a> {
    Sandbox,
    Credential,
    Workspace,
    Slot(&'a str),
}

/// A slot key carries its durable agent ID. Workspace and global keys carry no agent ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_identity_rule(scope, result)))]
pub fn slot_identity(scope: Scope<'_>) -> Option<&str> {
    match scope {
        Scope::Slot(slot) => Some(slot),
        _ => None,
    }
}

/// Global invalidations read the whole unfinished journal. Other global requests need no read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingRead {
    Global,
    Target,
    Skip,
}

/// Pick the reconciliation read from the admitted scope and descendant policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_read_rule(scope, descendants, result)))]
pub fn pending_read(scope: Scope<'_>, descendants: Descendants) -> PendingRead {
    match scope {
        Scope::Sandbox | Scope::Credential => match descendants {
            Descendants::Invalidate => PendingRead::Global,
            _ => PendingRead::Skip,
        },
        _ => PendingRead::Target,
    }
}

/// A held row or a pending target wins before any descendant scan.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetRead {
    Hold,
    Descendants,
    Clear,
}

/// Only a destructive workspace request needs a scan of other unsettled operations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures target_read_rule(held, pending, scope, descendants, result)))]
pub fn target_read(held: bool, pending: bool, scope: Scope<'_>, descendants: Descendants) -> TargetRead {
    if held || pending {
        TargetRead::Hold
    } else if matches!(scope, Scope::Workspace) && matches!(descendants, Descendants::Invalidate) {
        TargetRead::Descendants
    } else {
        TargetRead::Clear
    }
}

/// Worktree evidence is usable only with both slot and workspace coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_worktree_rule(worktree, slot, workspace, result)))]
pub fn historical_worktree(worktree: Option<&str>, slot: Option<&str>, workspace: Option<&str>) -> bool {
    worktree.is_none() || (slot.is_some() && workspace.is_some())
}

/// Destruction requires positive evidence that the pending operation belongs to another workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_member_rule(member, target, result)))]
pub fn pending_member(member: Option<&str>, target: Option<&str>) -> bool {
    match (member, target) {
        (Some(member), Some(target)) => member == target,
        _ => true,
    }
}

/// Allow at most the authority payload budget, including exactly the last byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_bytes_rule(bytes, budget, result)))]
pub fn authority_bytes(bytes: usize, budget: usize) -> bool {
    bytes <= budget
}

/// A pinned authority column determines the permitted disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_column_rule(column, result)))]
pub fn authority_column(column: usize) -> (Disposition, Option<usize>) {
    match column {
        0 => (Disposition::Present, None),
        1 => (Disposition::Absent, Some(0)),
        _ => (Disposition::Absent, Some(1)),
    }
}

/// Absence history is either empty or contains its ordered first and last fences.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures absence_bounds_rule(first, last, result)))]
pub fn absence_bounds(first: Option<u64>, last: Option<u64>) -> bool {
    match (first, last) {
        (None, None) => true,
        (Some(a), Some(b)) => a <= b,
        _ => false,
    }
}

/// The stored high water is witnessed by the newest record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures high_water_rule(fences, stored, result)))]
pub fn high_water(fences: &[u64], stored: u64) -> bool {
    let mut seen = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fences@.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] fences@[i] <= stored,
            seen <==> exists|i: int| 0 <= i < index && #[trigger] fences@[i] == stored,
        decreases fences@.len() - index,
    ))]
    while index < fences.len() {
        let fence = fences[index];
        if fence > stored {
            return false;
        }
        if fence == stored {
            seen = true;
        }
        index += 1;
    }
    seen
}

/// Append one authority-table row only when the resource was previously unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creates_authority_rule(records, result)))]
pub fn creates_authority(records: usize) -> bool {
    records == 0
}

/// Given the two coordinates and their actual scopes, authorize the decoded table row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures row_lineage_rule(fence, observed, expected, scope, stored_scope, result)))]
pub fn row_lineage(fence: u64, observed: Disposition, expected: Disposition, scope: u64, stored_scope: u64) -> bool {
    fence != 0 && scope == stored_scope
        && matches!((observed, expected), (Disposition::Present, Disposition::Present) | (Disposition::Absent, Disposition::Absent))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    LatestPresent,
    FirstAbsent,
    LastAbsent,
}

/// Select the endpoint for the indicated column, preferring earlier input for first absence and later input for latest records.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures endpoint_replaced_rule(endpoint, disposition, current, candidate, result)))]
pub fn endpoint_replaced(endpoint: Endpoint, disposition: Disposition, current: Option<u64>, candidate: u64) -> bool {
    match endpoint {
        Endpoint::LatestPresent if matches!(disposition, Disposition::Present) => match current { Some(fence) => candidate >= fence, None => true },
        Endpoint::FirstAbsent if matches!(disposition, Disposition::Absent) => match current { Some(fence) => candidate < fence, None => true },
        Endpoint::LastAbsent if matches!(disposition, Disposition::Absent) => match current { Some(fence) => candidate >= fence, None => true },
        _ => false,
    }
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Resource<'a> {
    Worktree(&'a str, &'a str),
    Home(&'a str),
    Skill(&'a str, &'a str),
    Process(&'a str, Option<u64>),
}

/// A decoded resource must have the exact tag and key coordinates of its indexed row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resource_matches_rule(a, b, result)))]
pub fn resource_matches(a: Resource<'_>, b: Resource<'_>) -> bool {
    match (a, b) {
        (Resource::Worktree(w, n), Resource::Worktree(x, y))
        | (Resource::Skill(w, n), Resource::Skill(x, y)) => w == x && n == y,
        (Resource::Home(x), Resource::Home(y)) => x == y,
        (Resource::Process(x, n), Resource::Process(y, m)) => x == y && n == m,
        _ => false,
    }
}

/// Global scopes carry no historical resource lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_uses_index_rule(scope, result)))]
pub fn scope_uses_index(scope: Scope<'_>) -> bool {
    matches!(scope, Scope::Workspace | Scope::Slot(_))
}

/// An absent high-water cell defaults to zero. A malformed present value stays an error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_fence_rule(high, result)))]
pub fn historical_fence(high: Option<&[u8]>) -> Option<u64> {
    crate::enforcement::read_stored_fence(high)
}
