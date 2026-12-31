//! Bind cleanup publication and replay to the scope snapshot held by the writer.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("conflict_capture_spec.rs");

use crate::mutation_receipt::FenceView;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Scope<'a> {
    Slot(&'a str, &'a str),
    Workspace(&'a str),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capture {
    Slot,
    Workspace,
    Refuse,
}

/// Bind the held scope to the requested workspace and, for slots, the exact slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_scope_rule(scope, workspace, slot, result)))]
pub fn capture_scope(scope: Scope<'_>, workspace: &str, slot: &str) -> Capture {
    match scope {
        Scope::Slot(w, s) if w == workspace && s == slot => Capture::Slot,
        Scope::Workspace(w) if w == workspace => Capture::Workspace,
        _ => Capture::Refuse,
    }
}

/// Only a started operation may run the on-disk binding check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_writable_rule(status, result)))]
pub fn evidence_writable(status: i64) -> bool {
    status == 1
}

/// An opening permit can finish a refusal only for its own operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refusal_permit_rule(action, operation, expected, result)))]
pub fn refusal_permit(action: &str, operation: &str, expected: &str) -> bool {
    action == "open_agent_complete" && operation == expected
}

/// Captured evidence must refer to a live or rejected opening on the slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opening_receipt_rule(action, status, result)))]
pub fn opening_receipt(action: &str, status: i64) -> bool {
    action == "open_agent_complete" && matches!(status, 1 | 3)
}

/// Observe at least the originating fence, even when the scope observation was older.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_fence_rule(child, origin, result)))]
pub fn observation_fence(child: u64, origin: u64) -> u64 {
    if child > origin { child } else { origin }
}

/// A missing workspace starts at barrier zero. Only a positive blocked barrier refers back.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_workspace_rule(current, result)))]
pub fn observed_workspace(current: Option<(i64, i64)>) -> i64 {
    match current {
        Some((value, 1)) if value > 0 => value - 1,
        Some((value, _)) => value,
        None => 0,
    }
}

/// Evidence from a replaced SQLite store cannot supersede binding evidence locally.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_store_rule(captured, current, result)))]
pub fn evidence_store(captured: &str, current: &str) -> bool {
    captured == current
}

/// A strictly later sandbox barrier alone retires all evidence of the earlier sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_advanced_rule(captured, current, result)))]
pub fn sandbox_advanced(captured: i64, current: i64) -> bool {
    current > captured
}

/// Detect when the loss itself is the tail, so there is no later state to corroborate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures last_admission_rule(rank, admissions, result)))]
pub fn last_admission(rank: i64, admissions: i64) -> bool {
    rank == admissions
}

/// An empty suffix has no terminal witness, even in a scope with zero completions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_witness_rule(ranks, completions, result)))]
pub fn completion_witness(ranks: &[i64], completions: i64) -> bool {
    let mut found = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ranks@.len(),
            forall|i:int| 0 <= i < index ==> #[trigger] ranks@[i] <= completions,
            found <==> exists|i:int| 0 <= i < index && #[trigger] ranks@[i] == completions,
        decreases ranks@.len() - index,
    ))]
    while index < ranks.len() {
        let rank = ranks[index];
        if rank > completions {
            return false;
        }
        if rank == completions {
            found = true;
        }
        index += 1;
    }
    found
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FenceLimit {
    AgentSlot(u64),
    Workspace(u64),
}

/// Slot-local evidence must fall between origin and current child. Parent evidence is bounded only by the permit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_lineage_rule(recorded, stored, upper, result)))]
pub fn workspace_lineage(
    recorded: (u64, u64, i64, i64, Option<i64>),
    stored: (u64, i64, i64, i64),
    upper: FenceLimit,
) -> bool {
    let in_range = match upper {
        FenceLimit::AgentSlot(max) => stored.0 <= recorded.1 && recorded.1 <= max,
        FenceLimit::Workspace(max) => recorded.1 <= max,
    };
    in_range && recorded.0 == stored.0 && recorded.2 == stored.1
        && recorded.3 == stored.2 && recorded.4 == Some(stored.3)
}

/// A purge permit can rely only on a child fence at or below the held fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_ceiling_rule(fenced, upper, result)))]
pub fn purge_ceiling(fenced: u64, upper: FenceLimit) -> bool {
    match upper {
        FenceLimit::AgentSlot(bound) => fenced <= bound,
        FenceLimit::Workspace(_) => false,
    }
}

/// Validate durable numeric coordinates after wire parsing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refusal_limits_rule(value, result)))]
pub fn refusal_limits(value: FenceView<'_>) -> bool {
    value.generation > 0 && value.originating_fence > 0
        && value.fenced_at >= value.originating_fence && value.sandbox_barrier >= 0
        && value.workspace_barrier >= 0 && value.admission_rank > 0
}

/// Both variable-length names are limited by their encoded byte lengths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures coordinate_lengths_rule(workspace, slot, result)))]
pub fn coordinate_lengths(workspace: &[u8], slot: &[u8]) -> bool {
    !workspace.is_empty() && workspace.len() <= 256 && !slot.is_empty() && slot.len() <= 256
}

/// A stored operation is a 32-byte digest in lower-case hexadecimal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_digest_rule(bytes, result)))]
pub fn operation_digest(bytes: &[u8]) -> bool {
    crate::enforcement::lower_hex(bytes, 64)
}
