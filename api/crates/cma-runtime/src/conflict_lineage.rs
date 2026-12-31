//! Decide which retained admissions still certify the absence of a slot binding.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("conflict_lineage_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    Invalid,
    Refuse,
    Empty,
    Read(i64),
}

/// Distinguish corrupt arithmetic from an admission gap beyond the retained history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_window_rule(loser, admissions, capacity, result)))]
pub fn history_window(loser: i64, admissions: i64, capacity: i64) -> Window {
    match admissions.checked_sub(loser) {
        None => Window::Invalid,
        Some(n) if n < 0 || n > capacity => Window::Refuse,
        Some(0) => Window::Empty,
        Some(n) => Window::Read(n),
    }
}

/// Reject a partial read even when the retained prefix is contiguous.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_length_rule(actual, expected, result)))]
pub fn history_length(actual: i64, expected: i64) -> bool {
    actual == expected
}

/// The first later receipt has the immediately following admission rank.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_at_rule(loser, offset, stored, result)))]
pub fn admission_at(loser: i64, offset: i64, stored: i64) -> Option<bool> {
    let first = loser.checked_add(1)?;
    let rank = first.checked_add(offset)?;
    Some(rank == stored)
}

/// Require the exact purge operation and slot from the decoded wire result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_identity_rule(actual, operation, slot, requested, result)))]
pub fn purge_identity(actual: &str, operation: &str, slot: &str, requested: &str) -> bool {
    actual == operation && slot == requested
}

/// Only a writer blocked by the immediately following removal can refer to this barrier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closing_barrier_rule(barrier, blocked, result)))]
pub fn closing_barrier(barrier: i64, blocked: i64) -> Option<i64> {
    if blocked == 1 && barrier > 0 {
        Some(barrier - 1)
    } else {
        None
    }
}

/// A receipt for another operation cannot establish the identity of the active purge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_purge_rule(operation, requested, rank, active, result)))]
pub fn active_purge(operation: &str, requested: &str, rank: i64, active: i64) -> bool {
    operation == requested && rank == active
}

/// An admitted loss must precede the consuming purge in the same admission sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_lineage_rule(origin, stored, fenced, rank, actual, purge, result)))]
pub fn purge_lineage(origin: u64, stored: u64, fenced: u64, rank: i64, actual: i64, purge: i64) -> bool {
    origin == stored && fenced >= stored && rank == actual && actual < purge
}

/// The same process-independent purge must have the same workspace and slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_coordinates_rule(workspace, slot, requested_workspace, requested_slot, result)))]
pub fn permit_coordinates(workspace: &str, slot: &str, requested_workspace: &str, requested_slot: &str) -> bool {
    workspace == requested_workspace && slot == requested_slot
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    Retain,
    Superseded,
    QueryPending,
}

/// Only the first newer blocked barrier needs the pending-removal lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_action_rule(evidence, current, result)))]
pub fn removal_action(evidence: i64, current: Option<(i64, i64)>) -> Removal {
    match current {
        Some((barrier, blocked)) if barrier > evidence => {
            if blocked == 0 || barrier > evidence + 1 {
                Removal::Superseded
            } else {
                Removal::QueryPending
            }
        }
        _ => Removal::Retain,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    Reject,
    Pending,
    DecodePurge,
    DecodeRefusal,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Admission<'a> {
    pub operation: &'a str,
    pub action: &'a str,
    pub sandbox_barrier: i64,
    pub workspace_barrier: i64,
    pub generation: &'a [u8],
    pub boot_id: Option<&'a str>,
    pub state: i64,
    pub terminal_rank: Option<i64>,
    pub outcome: Option<&'a [u8]>,
}

/// Never reinterpret the active purge as an earlier completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures later_evidence_rule(row, barriers, active, result)))]
pub fn later_evidence(row: Admission<'_>, barriers: (i64, i64), active: Option<&str>) -> Evidence {
    if row.sandbox_barrier != barriers.0 || row.workspace_barrier != barriers.1 {
        return Evidence::Reject;
    }
    let reserved_generation = crate::enforcement::exact_bytes(row.generation, b"\0\0\0\0\0\0\0\0");
    if let Some(id) = active {
        if id == row.operation {
            return if row.action == "purge_agent_slot" && row.state == 1
                && row.terminal_rank.is_none() && row.outcome.is_none()
                && reserved_generation && row.boot_id.is_none() {
                Evidence::Pending
            } else {
                Evidence::Reject
            };
        }
    }
    if row.terminal_rank.is_none() || row.outcome.is_none() {
        return Evidence::Reject;
    }
    if row.action == "purge_agent_slot" && row.state == 2
        && reserved_generation && row.boot_id.is_none() {
        Evidence::DecodePurge
    } else if row.action == "open_agent_complete" && row.state == 3 {
        Evidence::DecodeRefusal
    } else {
        Evidence::Reject
    }
}

/// The original opening receipt may still be running or have a durable refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_loser_rule(action, state, sandbox, workspace, expected, result)))]
pub fn retained_loser(action: &str, state: i64, sandbox: i64, workspace: i64, expected: (i64, i64)) -> bool {
    action == "open_agent_complete" && matches!(state, 1 | 3)
        && sandbox == expected.0 && workspace == expected.1
}

/// A fence from a later store incarnation cannot justify this removal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_origin_rule(store, current_store, generation, current, fenced, origin, result)))]
pub fn cleanup_origin(store: &str, current_store: &str, generation: u64, current: u64, fenced: u64, origin: u64) -> bool {
    store == current_store && generation > 0 && generation <= current && fenced > 0 && origin > 0
}

/// Preserve the generation-free sentinel used by receipts without a process identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures boot_lineage_rule(generation, boot, expected, result)))]
pub fn boot_lineage(generation: &[u8], boot: Option<&str>, expected: u64) -> Option<bool> {
    if crate::enforcement::exact_bytes(generation, b"\0\0\0\0\0\0\0\0") {
        return Some(boot.is_none());
    }
    if boot.is_none() {
        return Some(false);
    }
    match crate::enforcement::decode_fence(generation) {
        Some(value) => Some(value == expected),
        None => None,
    }
}

/// Rows from older workspace or sandbox barriers cannot certify the current absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures matching_barriers_rule(sandbox, workspace, expected, result)))]
pub fn matching_barriers(sandbox: i64, workspace: i64, expected: (i64, i64)) -> bool {
    (sandbox, workspace) == expected
}

/// Check the decoded receipt against its precise admission, subject and accepted fence interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refusal_matches_rule(fence, scope, receipt, ceilings, result)))]
pub fn refusal_matches(
    fence: crate::mutation_receipt::FenceView<'_>,
    scope: (&str, &str, &str),
    receipt: (&str, u64, i64, i64, i64),
    ceilings: (u64, u64),
) -> bool {
    fence.store_id == scope.0
        && fence.workspace_id == scope.1
        && fence.slot_id == scope.2
        && fence.generation > 0
        && fence.generation <= ceilings.0
        && fence.operation == receipt.0
        && fence.originating_fence == receipt.1
        && fence.fenced_at >= receipt.1
        && fence.fenced_at <= ceilings.1
        && fence.sandbox_barrier == receipt.2
        && fence.workspace_barrier == receipt.3
        && fence.admission_rank == receipt.4
}
