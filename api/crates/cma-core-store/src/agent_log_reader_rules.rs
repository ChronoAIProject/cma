//! Bounds, lineage, and storage evidence required by Agent log readers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_log_reader_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const COMPATIBILITY_PAGE_ROWS: u64 = 200;

/// The compatibility endpoint accepts a nonzero request of at most 200 rows.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures compatibility_page_size(limit, r)))]
pub fn permits_compatibility_page(limit: u16) -> bool {
    limit != 0 && limit as u64 <= COMPATIBILITY_PAGE_ROWS
}

/// The visible prefix never extends past the Agent snapshot or the requested count.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures authorized_agent_end(after, authorized, limit, r)))]
pub fn authorized_end(after: u64, authorized: u64, limit: u16) -> u64 {
    if authorized <= after {
        return authorized;
    }
    after + (limit as u64).min(authorized - after)
}

/// A requested segment range stays within the captured and representable history.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures admissible_agent_range(after, through, captured, maximum, r)))]
pub fn permits_segment_range(after: i64, through: i64, captured: i64, maximum: i64) -> bool {
    after <= through && through <= captured && through <= maximum
}

/// Read active proof when enabled and the requested prefix reaches active rows or is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_active_proof(enabled, after, end, active_start, r)))]
pub fn needs_active_proof(enabled: bool, after: u64, end: u64, active_start: u64) -> bool {
    enabled && (end >= active_start || after == end)
}

/// Deliver only rows in the requested half-open interval.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures requested_agent_row(after, end, seq, r)))]
pub fn requested_row(after: u64, end: u64, seq: u64) -> bool {
    after < seq && seq <= end
}

/// Retry capacity failures with half the original range and the same starting cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_point_retry_window(after, through, r)))]
pub fn shorter_point_window(after: u64, through: u64) -> Option<u64> {
    if through <= after {
        return None;
    }
    let rows = through - after;
    if rows <= 1 {
        return None;
    }
    Some(after + rows / 2)
}

/// The immutable-seal path only reads nonempty ranges strictly before the active segment.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures sealed_agent_prefix(after, through, active_start, r)))]
pub fn sealed_prefix(after: u64, through: u64, active_start: u64) -> bool {
    after < through && through < active_start
}

/// The creation row belongs to sequence one and the Agent's original workspace and worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_creation_lineage(seq, workspace, worktree, expected_workspace, expected_worktree, r)))]
pub fn creation_lineage(
    seq: u64,
    workspace: &str,
    worktree: &str,
    expected_workspace: &str,
    expected_worktree: &str,
) -> bool {
    seq == 1 && workspace == expected_workspace && worktree == expected_worktree
}

/// A containing seal is in the captured incarnation, encloses this row, and precedes the active segment.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures containing_agent_seal(same_identity, first, last, ordinal, active, seq, r)))]
pub fn containing_seal(
    same_identity: bool,
    first: i64,
    last: i64,
    ordinal: i64,
    active: i64,
    seq: i64,
) -> bool {
    same_identity && first <= seq && seq <= last && ordinal < active
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealNeighbors {
    pub previous: Option<i64>,
    /// `None` means the current seal is adjacent to the active head.
    pub next_seal: Option<i64>,
}

/// A validated containing seal is strictly before the active segment.
#[cfg_attr(verus_keep_ghost, verus_spec(r =>
    requires ordinal < active,
    ensures neighboring_agent_seals(ordinal, active, r)
))]
pub fn seal_neighbors(ordinal: i64, active: i64) -> SealNeighbors {
    let previous = if ordinal > 0 { Some(ordinal - 1) } else { None };
    let successor = ordinal + 1;
    let next_seal = if successor == active {
        None
    } else {
        Some(successor)
    };
    SealNeighbors {
        previous,
        next_seal,
    }
}

/// Only a clearly legacy Agent with a readable ID can proceed to sidecar checks.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_agent_for_sidecars(legacy_version, has_markers, agent_id, r)))]
pub fn old_agent_for_sidecars(
    legacy_version: bool,
    has_markers: bool,
    agent_id: Option<&str>,
) -> Option<&str> {
    if legacy_version && !has_markers {
        agent_id
    } else {
        None
    }
}

/// Choose the Agent identity field for per-Agent sidecars. The rollout policy is global.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_sidecar_field(name, policy, heads, projections, r)))]
pub fn sidecar_field(
    name: &str,
    policy: &str,
    heads: &str,
    projections: &str,
) -> Option<&'static str> {
    if name == policy {
        None
    } else if name == heads || name == projections {
        Some("_id")
    } else {
        Some("agent_id")
    }
}

/// An ordered audit update is complete only when its full count is acknowledged without write errors.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures acknowledged_agent_audit(observed, expected, no_write_errors, write_concern_error, r)))]
pub fn audit_batch_acknowledged(
    observed: i64,
    expected: i64,
    no_write_errors: bool,
    write_concern_error: bool,
) -> bool {
    observed == expected && no_write_errors && !write_concern_error
}

/// Scan a nonempty inclusive segment range within the entry cap.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures segment_scan_range(start, end, maximum, r)))]
pub fn permits_segment_scan(start: i64, end: i64, maximum: i64) -> bool {
    start <= end && end as i128 - start as i128 + 1 <= maximum as i128
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRow {
    Accepted,
    SequenceConflict,
    InvalidCreation,
}

/// Report sequence and ownership conflicts before an invalid creation event.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_source_row(owner, sequence, expected, end, created, r)))]
pub fn source_row(
    owner: bool,
    sequence: Option<i64>,
    expected: i64,
    end: i64,
    created: bool,
) -> SourceRow {
    if !owner || sequence != Some(expected) || expected > end {
        SourceRow::SequenceConflict
    } else if (expected == 1) != created {
        SourceRow::InvalidCreation
    } else {
        SourceRow::Accepted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SOURCE_ROW_BYTES: i64 = 16 * 1024 * 1024;

/// Charge one bounded raw BSON row without overflowing the segment allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures segment_scan_bytes(bytes, size, maximum, r)))]
pub fn charge_segment_row(bytes: i64, size: i64, maximum: i64) -> Option<i64> {
    if size > SOURCE_ROW_BYTES {
        return None;
    }
    let total = bytes.checked_add(size)?;
    if total <= maximum {
        Some(total)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyPrefixState {
    Ahead,
    Stale,
    Current,
}

/// A future head or revision is corrupt. Any older coordinate requires fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_agent_prefix_state(head, revision, captured_head, captured_revision, r)))]
pub fn legacy_prefix_state(
    head: u64,
    revision: u64,
    captured_head: u64,
    captured_revision: u64,
) -> LegacyPrefixState {
    if head > captured_head || revision > captured_revision {
        LegacyPrefixState::Ahead
    } else if head < captured_head || revision != captured_revision {
        LegacyPrefixState::Stale
    } else {
        LegacyPrefixState::Current
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyPrefixEvidence {
    pub head: u64,
    pub entries: u64,
    pub bytes: usize,
    pub through: u64,
    pub history_matches: bool,
    pub zero_head_hash: bool,
}

/// The stored counters, provenance, and semantic cursor must cover the same bounded prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_agent_prefix_shape(&evidence, max_entries, max_bytes, r)))]
pub fn legacy_prefix_shape(
    evidence: LegacyPrefixEvidence,
    max_entries: u64,
    max_bytes: usize,
) -> bool {
    evidence.history_matches
        && evidence.entries == evidence.head
        && evidence.entries <= max_entries
        && evidence.bytes <= max_bytes
        && (evidence.head != 0 || (evidence.bytes == 0 && evidence.zero_head_hash))
        && evidence.through == evidence.head
}

/// A retained turn must start at a positive sequence covered by the snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retained_turn_range(turn, head, r)))]
pub fn retained_turn_in_range(turn: u64, head: u64) -> bool {
    turn != 0 && turn <= head
}

/// Only the original start event at the requested position proves a retained turn.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retained_turn_evidence(turn, owner, sequence, start, r)))]
pub fn retained_turn_start(turn: u64, owner: bool, sequence: u64, start: Option<u64>) -> bool {
    owner && sequence == turn && start == Some(turn)
}
