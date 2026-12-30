//! Bounds, lineage, and storage evidence required by Agent log readers.

use runtime_proofs::*;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_log_reader_rules_spec.rs");

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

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

// MongoDB Limits and Thresholds, BSON Document Size: https://www.mongodb.com/docs/manual/reference/limits/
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

/// Charge one raw result without exceeding the reader's byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures bounded_read_length(used, size, cap, r)))]
pub fn bounded_read_bytes(used: usize, size: usize, cap: usize) -> Option<usize> {
    let total = used.checked_add(size)?;
    if total <= cap {
        Some(total)
    } else {
        None
    }
}

/// A point is usable only when it is the expected row and belongs to the captured Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures captured_point_row(owner, sequence, expected, r)))]
pub fn captured_point_matches(owner: bool, sequence: u64, expected: Option<u64>) -> bool {
    owner && expected == Some(sequence)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointProofSource {
    Active,
    CachedSeal,
    ReadSeal,
}

/// The active unit takes precedence over any cached immutable seal.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures point_proof_source_rule(sequence, active_start, cached, r)))]
pub fn point_proof_source(
    sequence: i64,
    active_start: i64,
    cached: Option<(i64, i64)>,
) -> PointProofSource {
    if sequence >= active_start {
        PointProofSource::Active
    } else if matches!(cached, Some((first, last)) if first <= sequence && sequence <= last) {
        PointProofSource::CachedSeal
    } else {
        PointProofSource::ReadSeal
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const PREVIEW_RESERVE: usize = 128;

/// A preview must have time left and enough bytes for the next response envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preview_read_admission(expired, remaining, r)))]
pub fn permits_preview_read(expired: bool, remaining: usize) -> bool {
    !expired && remaining >= PREVIEW_RESERVE
}

/// The raw document must fit after reserving the preview envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preview_read_capacity(remaining, r)))]
pub fn preview_payload_capacity(remaining: usize) -> usize {
    remaining.saturating_sub(PREVIEW_RESERVE)
}

/// A size marker describes the full retained raw document exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preview_size_binding(marker, size, r)))]
pub fn preview_size_matches(marker: i64, size: i64) -> bool {
    marker == size
}

/// A captured segment head must bind the same identity, revision, and last row as its aggregate.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures segment_head_binding(owner, incarnation, revision, sequence, expected_revision, expected_sequence, r)))]
pub fn captured_head_matches(
    owner: bool,
    incarnation: bool,
    revision: i64,
    sequence: Option<u64>,
    expected_revision: i64,
    expected_sequence: u64,
) -> bool {
    owner && incarnation && revision == expected_revision && sequence == Some(expected_sequence)
}

/// Apply both optional limits to the active tail.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures captured_active_tail_limits(entries, bytes, cap, r)))]
pub fn active_tail_fits(entries: i64, bytes: i64, cap: Option<(i64, i64)>) -> bool {
    match cap {
        Some((max_entries, max_bytes)) => entries <= max_entries && bytes <= max_bytes,
        None => true,
    }
}

/// Read one extra row to catch unexpected legacy entries beyond the cap.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_read_cursor_limit(max_entries, r)))]
pub fn legacy_scan_limit(max_entries: u64) -> i64 {
    max_entries.saturating_add(1).min(i64::MAX as u64) as i64
}

/// Accept the next contiguous legacy source row within the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures next_legacy_source_row(consumed, sequence, head, r)))]
pub fn next_legacy_row(consumed: u64, sequence: u64, head: u64) -> bool {
    consumed.checked_add(1) == Some(sequence) && sequence <= head
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const INTEGRITY_FORMAT: i64 = 1;

/// Only the original signed metadata format is interpreted as a legacy proof.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_integrity_format(version, r)))]
pub fn supports_legacy_integrity(version: i64) -> bool {
    version == INTEGRITY_FORMAT
}

/// The existing log and the pending append must fit both independent limits.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_append_capacity(existing, pending, limits, r)))]
pub fn legacy_append_fits(
    existing: (u64, usize),
    pending: (u64, usize),
    limits: (u64, usize),
) -> bool {
    let Some(count) = existing.0.checked_add(pending.0) else {
        return false;
    };
    count <= limits.0 && bounded_read_bytes(existing.1, pending.1, limits.1).is_some()
}

/// A revision-only mutation may carry proof only for the exact retained history and cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_integrity_carry(proof, current, same_history, same_conversation, r)))]
pub fn permits_legacy_integrity_carry(
    proof: (u64, u64, u64),
    current: (u64, u64),
    same_history: bool,
    same_conversation: bool,
) -> bool {
    let (revision, head, through) = proof;
    let (current_revision, current_head) = current;
    revision == current_revision
        && same_history
        && same_conversation
        && head == current_head
        && through == current_head
}

/// The captured last row must match Agent identity and sequence. Recovery
/// also refuses a row carrying the quarantine marker.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_tail_identity(owner, sequence, head, quarantined, r)))]
pub fn legacy_tail_matches(owner: bool, sequence: u64, head: u64, quarantined: bool) -> bool {
    owner && sequence == head && !quarantined
}

/// The quarantine update confirms custody only when it matches one incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_quarantine_match_count(matched, r)))]
pub fn legacy_quarantine_matched(matched: u64) -> bool {
    matched == 1
}

/// An append offset is zero-based and follows the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_append_position(head, offset, r)))]
pub fn legacy_append_sequence(head: u64, offset: u64) -> Option<u64> {
    let Some(prior) = head.checked_add(offset) else {
        return None;
    };
    prior.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InactivityProgressShape {
    pub revision: u64,
    pub head: u64,
    pub through: u64,
    pub bytes: usize,
    pub lineage_matches: bool,
    pub zero_tail: bool,
    pub certified: bool,
}

/// A stored dormant audit is a bounded prefix of the observed Agent.
/// A certified prefix must be nonempty and finish at its recorded head.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_inactivity_progress(progress, current, limits, r)))]
pub fn inactivity_progress_valid(
    progress: &InactivityProgressShape,
    current: (u64, u64),
    limits: (u64, usize),
) -> bool {
    progress.lineage_matches
        && progress.revision <= current.0
        && progress.head <= current.1
        && progress.through <= progress.head
        && progress.head <= limits.0
        && progress.bytes <= limits.1
        && (progress.through > 0 || (progress.bytes == 0 && progress.zero_tail))
        && (!progress.certified || (progress.through > 0 && progress.through == progress.head))
}

/// A stored prefix stays current only for its exact observed revision and head.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_inactivity_current(stored, current, r)))]
pub fn inactivity_position_current(stored: (u64, u64), current: (u64, u64)) -> bool {
    stored.0 == current.0 && stored.1 == current.1
}

/// Advance at least one source row and never advance past the observed head.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_inactivity_page(through, page_rows, head, r)))]
pub fn inactivity_page_fits(through: u64, page_rows: u64, head: u64) -> bool {
    let Some(end) = through.checked_add(page_rows) else {
        return false;
    };
    page_rows > 0 && end <= head
}

/// The projected BSON length must fit the original nonempty document bound.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures legacy_inactivity_size(size, maximum, r)))]
pub fn inactivity_row_size(size: i64, maximum: usize) -> Option<usize> {
    if size <= 0 || size as i128 > maximum as i128 {
        return None;
    }
    Some(size as usize)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PUBLICATION_WITNESS_ROWS: u8 = 2;

/// Retain at most the newest publication and one ordering witness.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_witness_row_count(seen, r)))]
pub fn publication_witness_count(seen: u8) -> bool {
    seen <= PUBLICATION_WITNESS_ROWS
}

/// The second receipt must witness a strictly older publication head.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_witness_order(newest, witness, r)))]
pub fn publication_witness_is_older(newest: i64, witness: i64) -> bool {
    witness < newest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationPosition<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub head_revision: i64,
    pub last_seq: i64,
    pub active_ordinal: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationResultPosition {
    pub revision: Option<u64>,
    pub last_seq: Option<u64>,
}

/// Only the full-Agent witness format for this Agent can enter validation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_witness_owner(format, owner, agent, r)))]
pub fn publication_witness_eligible(format: i64, owner: &str, agent: &str) -> bool {
    format == 2 && owner == agent
}

/// A publication may predate an audit revision, but it must name the same
/// incarnation and source position and attest the exact current Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(r =>
    ensures current_publication_position(receipt, certified, result, agent, r)
))]
pub fn publication_position_matches(
    receipt: &PublicationPosition<'_>,
    certified: &PublicationPosition<'_>,
    result: PublicationResultPosition,
    agent: (&str, u64, u64),
) -> bool {
    receipt.incarnation == agent.0
        && receipt.agent == certified.agent
        && receipt.incarnation == certified.incarnation
        && receipt.head_revision <= certified.head_revision
        && receipt.last_seq == certified.last_seq
        && receipt.active_ordinal == certified.active_ordinal
        && result.revision == Some(agent.1)
        && result.last_seq == Some(agent.2)
}

/// The consumed tail has no missing or extra rows and matches the stored byte total.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures captured_active_tail_complete(next, end, observed, stored, r)))]
pub fn active_tail_complete(next: i64, end: i64, observed: i64, stored: i64) -> bool {
    end.checked_add(1) == Some(next) && observed == stored
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveProofState {
    Corrupt,
    Stale,
    Current,
}

/// An older certificate can fall back only if it belongs to this source and
/// does not contradict the captured head at the same head revision.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures active_proof_position(stored, captured, same_identity, equal_head, r)))]
pub fn active_proof_state(
    stored: (i64, i64),
    captured: (i64, i64),
    same_identity: bool,
    equal_head: bool,
) -> ActiveProofState {
    if !same_identity
        || stored.0 > captured.0
        || stored.1 > captured.1
        || (stored.0 == captured.0 && !equal_head)
    {
        ActiveProofState::Corrupt
    } else if stored.0 < captured.0 || stored.1 < captured.1 {
        ActiveProofState::Stale
    } else {
        ActiveProofState::Current
    }
}

/// A persisted certificate must match the existing document or insert one.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures active_proof_acknowledgement(matched, inserted, r)))]
pub fn active_proof_write_confirmed(matched: u64, inserted: bool) -> bool {
    matched == 1 || inserted
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedActiveProof {
    Publish,
    Retain,
    Conflict,
}

/// A validated certificate already present for this head must match the
/// scanned leaves. Only an absent certificate needs a write.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures prepared_active_proof_disposition(existing_matches, r)))]
pub fn prepared_active_proof(existing_matches: Option<bool>) -> PreparedActiveProof {
    match existing_matches {
        None => PreparedActiveProof::Publish,
        Some(true) => PreparedActiveProof::Retain,
        Some(false) => PreparedActiveProof::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateAdmission {
    Closed,
    Exhausted,
    Fence,
}

/// Only selected work advances the gate fence. A closed gate takes
/// precedence over an exhausted fence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_log_gate_admission(selected, fence, r)))]
pub fn gate_admission(selected: bool, fence: i64) -> GateAdmission {
    if !selected {
        GateAdmission::Closed
    } else if fence == i64::MAX {
        GateAdmission::Exhausted
    } else {
        GateAdmission::Fence
    }
}

/// A replacement advances the expected revision by one into the positive range.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_log_gate_successor(expected, r)))]
pub fn gate_successor_revision(expected: i64) -> Option<i64> {
    if expected < 0 {
        return None;
    }
    expected.checked_add(1)
}

/// Once set, the cohort seed stays fixed across policy replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_log_gate_policy_guard(observed, expected, seed, requested, r)))]
pub fn gate_policy_matches(observed: i64, expected: i64, seed: &str, requested: &str) -> bool {
    observed == expected && (seed == "" || seed == requested)
}

/// Confirm one gate document matched, including a matched no-op replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_log_gate_write_result(matched, r)))]
pub fn gate_write_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEASE_MILLIS: i64 = 120_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparationSlotObservation {
    pub holder_matches: bool,
    pub fingerprint_matches: bool,
    pub expires_at: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationSlotClaim {
    Reclaim(usize),
    ReplaceExpired(usize),
    Append,
    FingerprintConflict(usize),
    Busy,
}

/// A holder's own slot takes precedence over expired slots. Its fingerprint
/// must match, even if there is space to admit another holder.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_slot_selection(slots@, now, capacity, r)))]
pub fn select_preparation_slot(
    slots: &[PreparationSlotObservation],
    now: i64,
    capacity: usize,
) -> PreparationSlotClaim {
    let mut first_expired = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slots.len(),
            forall |i: int| 0 <= i < index ==> !(#[trigger] slots@[i]).holder_matches,
            match first_expired {
                Some(first) => first < index && first_expired_slot(slots@, now, first),
                None => forall |i: int| 0 <= i < index ==> (#[trigger] slots@[i]).expires_at > now,
            },
        decreases slots.len() - index
    ))]
    while index < slots.len() {
        let slot = &slots[index];
        if slot.holder_matches {
            return if slot.fingerprint_matches {
                PreparationSlotClaim::Reclaim(index)
            } else {
                PreparationSlotClaim::FingerprintConflict(index)
            };
        }
        if first_expired.is_none() && slot.expires_at <= now {
            first_expired = Some(index);
        }
        index += 1;
    }
    if let Some(index) = first_expired {
        PreparationSlotClaim::ReplaceExpired(index)
    } else if slots.len() < capacity {
        PreparationSlotClaim::Append
    } else {
        PreparationSlotClaim::Busy
    }
}

/// Calculate the requested lease expiry; the database separately caps it.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_slot_expiry(now, r)))]
pub fn preparation_expiry(now: i64) -> Option<i64> {
    now.checked_add(LEASE_MILLIS)
}

/// Accept the exact requested authority with its requested or capped expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures returned_preparation_slot(observed, requested, fingerprint_matches, r)))]
pub fn preparation_slot_matches(
    observed: (&str, i64, i64),
    requested: (&str, i64, i64),
    fingerprint_matches: bool,
) -> bool {
    observed.0 == requested.0
        && fingerprint_matches
        && observed.1 == requested.1
        && observed.2 <= requested.2
}

/// Bound the key and timestamp before building identity or parsing the time.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_request_bounds(key_bytes, time_bytes, r)))]
pub fn publication_request_fits(key_bytes: usize, time_bytes: usize) -> bool {
    key_bytes != 0 && key_bytes <= 512 && time_bytes <= 64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionRecordBounds {
    pub format: i64,
    pub agent_bytes: usize,
    pub incarnation_bytes: usize,
    pub owner_bytes: usize,
    pub agent_revision: i64,
    pub sequence: i64,
}

/// The stored position is representable and the original identity fields are bounded.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_admission_bounds(bounds, max_sequence, r)))]
pub fn publication_admission_fits(bounds: &AdmissionRecordBounds, max_sequence: i64) -> bool {
    bounds.format == 1
        && bounds.agent_bytes != 0
        && bounds.agent_bytes <= 512
        && bounds.incarnation_bytes == 64
        && bounds.owner_bytes != 0
        && bounds.owner_bytes <= 512
        && bounds.agent_revision >= 0
        && bounds.sequence >= 0
        && bounds.sequence <= max_sequence
}

/// Every receipt binds a positive writer proof. Only capacity recovery carries a
/// second positive proof, and that proof must name the recovery gate.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_admission_proofs(writer, recovery_required, recovery, r)))]
pub fn admission_gate_evidence_valid(
    writer: (bool, i64),
    recovery_required: bool,
    recovery: Option<(bool, i64)>,
) -> bool {
    writer.0
        && writer.1 >= 1
        && match recovery {
            Some((right_gate, revision)) => recovery_required && right_gate && revision >= 1,
            None => !recovery_required,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionRead {
    Corrupt,
    Conflict,
    Current,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationBinding<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub owner: &'a str,
    pub key: &'a str,
    pub appended_at: &'a str,
}

/// A row for another identity is corrupt even when its request also differs.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_admission_read(stored, requested, fingerprint, r)))]
pub fn classify_admission_read(
    stored: &PublicationBinding<'_>,
    requested: &PublicationBinding<'_>,
    fingerprint: bool,
) -> AdmissionRead {
    if stored.agent != requested.agent
        || stored.incarnation != requested.incarnation
        || stored.owner != requested.owner
        || stored.key != requested.key
    {
        AdmissionRead::Corrupt
    } else if !fingerprint || stored.appended_at != requested.appended_at {
        AdmissionRead::Conflict
    } else {
        AdmissionRead::Current
    }
}

/// A retained admission permits only the same operation and a representable
/// Agent position at or beyond its captured revision and sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_permit_position(same_operation, captured, observed, max_sequence, r)))]
pub fn publication_permit_valid(
    same_operation: bool,
    captured: (u64, u64),
    observed: (u64, u64),
    max_sequence: u64,
) -> bool {
    same_operation
        && captured.0 <= observed.0
        && observed.0 <= i64::MAX as u64
        && captured.1 <= observed.1
        && observed.1 <= max_sequence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionGatePolicy {
    pub allow_existing: bool,
    pub fence_recovery: bool,
    pub store_recovery: bool,
}

/// Pending-worker admission fences both gates with a fresh worker witness.
/// The legacy Activation row only carries the writer proof.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_admission_gates(recovery, pending_worker, r)))]
pub fn admission_gate_policy(recovery: bool, pending_worker: bool) -> AdmissionGatePolicy {
    AdmissionGatePolicy {
        allow_existing: !pending_worker,
        fence_recovery: recovery || pending_worker,
        store_recovery: recovery && !pending_worker,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PENDING_WORKER_PREFIX_BYTES: [u8; 18] = [
    b'p', b'e', b'n', b'd', b'i', b'n', b'g', b'-', b'w', b'o', b'r', b'k', b'e', b'r', b':', b'v',
    b'1', b':',
];

/// Reserve only the exact byte prefix; the caller owns the rest of the key.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_worker_namespace(key, r)))]
pub fn pending_worker_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    let prefix = &PENDING_WORKER_PREFIX_BYTES;
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), prefix.len() <= bytes.len(),
            bytes@ == key.spec_bytes(), prefix@ == PENDING_WORKER_PREFIX_BYTES@,
            forall |i: int| 0 <= i < index ==> bytes@[i] == #[trigger] prefix@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            proof! {
                let position = index as int;
                let input = key.spec_bytes();
                let reserved = PENDING_WORKER_PREFIX_BYTES@;
                assert(0 <= position < reserved.len());
                assert(input[position] != reserved[position]);
                assert(publication_worker_namespace(key, false)) by {
                    if !publication_worker_namespace(key, false) {
                        assert(input[position] == reserved[position]);
                    }
                }
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BATCH_ROWS: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BATCH_BYTES: usize = 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECORD_BYTES: usize = 256 * 1024;

/// Reject an oversized staged evidence row before attempting to flush the batch.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures staged_record_size(size, r)))]
pub fn staged_record_fits(size: usize) -> bool {
    size <= RECORD_BYTES
}

/// A replacement credits its old size and occupies the same row position.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures staged_batch_capacity(rows, used, previous, size, r)))]
pub fn staged_batch_bytes(
    rows: usize,
    used: usize,
    previous: Option<usize>,
    size: usize,
) -> Option<usize> {
    if !staged_record_fits(size) || (previous.is_none() && rows >= BATCH_ROWS) {
        return None;
    }
    let old_size = match previous {
        Some(bytes) => bytes,
        None => 0,
    };
    let Some(retained) = used.checked_sub(old_size) else {
        return None;
    };
    let Some(total) = retained.checked_add(size) else {
        return None;
    };
    if total > BATCH_BYTES {
        None
    } else {
        Some(total)
    }
}

/// Output-change evidence keeps its insert-only identity within a generation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures staged_evidence_write_kind(kind, r)))]
pub fn staged_insert_only(kind: &str) -> bool {
    kind == "output_change"
}

/// Bound the policy and require a selector when the policy enables rollout.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_policy_bounds(groups, enabled, seed_bytes, basis_points, r)))]
pub fn rollout_policy_fits(
    groups: (usize, usize),
    enabled: bool,
    seed_bytes: usize,
    basis_points: u16,
) -> bool {
    let Some(count) = groups.0.checked_add(groups.1) else {
        return false;
    };
    count <= 64
        && basis_points <= 10_000
        && seed_bytes <= 128
        && (basis_points == 0 || seed_bytes > 0)
        && (!enabled || count > 0 || basis_points > 0)
}

/// Recovery admission is restricted to the explicitly named Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_recovery_policy(recovery, owners, seed_bytes, basis_points, r)))]
pub fn rollout_cohort_fits_gate(
    recovery: bool,
    owners: usize,
    seed_bytes: usize,
    basis_points: u16,
) -> bool {
    !recovery || (owners == 0 && seed_bytes == 0 && basis_points == 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RolloutChoice {
    Refused,
    Selected,
    Bucket,
}

/// Evaluate a percentage bucket only when an enabled policy needs it.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_selection_order(enabled, explicit, basis_points, r)))]
pub fn rollout_choice(enabled: bool, explicit: bool, basis_points: u16) -> RolloutChoice {
    if !enabled {
        RolloutChoice::Refused
    } else if explicit {
        RolloutChoice::Selected
    } else if basis_points > 0 {
        RolloutChoice::Bucket
    } else {
        RolloutChoice::Refused
    }
}

/// A bucket equal to the percentage boundary stays outside the cohort.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_bucket_member(bucket, basis_points, r)))]
pub fn rollout_bucket_selected(bucket: u16, basis_points: u16) -> bool {
    bucket < basis_points
}

/// The exact named gate uses the first format, positive revision, and nonnegative fence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_gate_record_shape(right_gate, format, revision, fence, r)))]
pub fn rollout_gate_record_valid(right_gate: bool, format: i64, revision: i64, fence: i64) -> bool {
    right_gate && format == 1 && revision >= 1 && fence >= 0
}

/// Segment preparation can hold two leases. Capacity recovery can hold one.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_gate_capacity(recovery, r)))]
pub fn rollout_slot_capacity(recovery: bool) -> usize {
    if recovery {
        1
    } else {
        2
    }
}

/// A retained slot binds a holder, digest and issued fence with positive expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_stored_slot(holder_bytes, digest, fence, admission_fence, expiry, r)))]
pub fn rollout_slot_record_valid(
    holder_bytes: usize,
    digest: bool,
    fence: i64,
    admission_fence: i64,
    expiry: i64,
) -> bool {
    holder_bytes != 0
        && holder_bytes <= 1200
        && digest
        && fence >= 1
        && fence <= admission_fence
        && expiry > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_POLICY_JSON: usize = 48 * 1024;

/// Bound the encoded policy before parsing JSON.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_policy_json_size(bytes, r)))]
pub fn rollout_policy_json_fits(bytes: usize) -> bool {
    bytes <= MAX_POLICY_JSON
}

/// Explicit selectors use a nonempty bounded identifier, never the wildcard.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_policy_selector(id, r)))]
pub fn rollout_policy_id_fits(id: &str) -> bool {
    let bytes = id.as_bytes().len();
    bytes != 0 && bytes <= 512 && id != "*"
}

/// Legacy receipts omit the Agent witness field. Current receipts bind a valid witness.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_receipt_format(format, witness, r)))]
pub fn publication_witness_valid(format: i64, witness: Option<bool>) -> bool {
    matches!((format, witness), (1, None) | (2, Some(true)))
}

/// A receipt advances or retains the capture revision and covers at most 64
/// new rows. An empty write still records the first possible next sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_receipt_window(revisions, sequence, maximum, r)))]
pub fn publication_window_valid(
    revisions: (i64, i64),
    sequence: (i64, i64, i64),
    maximum: i64,
) -> bool {
    let (before, first, last) = sequence;
    if revisions.0 < 0 || revisions.1 < revisions.0 || before < 0 || before > last || last > maximum
    {
        return false;
    }
    publication_first_sequence(before) == Some(first) && last - before <= 64
}

/// A positive head revision carries predecessor evidence exactly after ordinal zero.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_receipt_head(revision, ordinal, predecessor, r)))]
pub fn publication_head_valid(revision: i64, ordinal: i64, predecessor: Option<bool>) -> bool {
    revision > 0
        && ordinal >= 0
        && match predecessor {
            None => ordinal == 0,
            Some(valid) => valid && ordinal > 0,
        }
}

/// A receipt belongs to the same Agent and incarnation on both sides of the
/// write, and its captured head must end at the resulting Agent's sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_receipt_source(current, updated, head, last_seq, r)))]
pub fn publication_source_matches(
    current: (&str, &str),
    updated: (&str, &str),
    head: (&str, &str, i64),
    last_seq: u64,
) -> bool {
    current.0 == updated.0
        && current.1 == head.1
        && updated.1 == head.1
        && head.0 == current.0
        && head.2 >= 0
        && head.2 as u64 == last_seq
}

/// Even an explicit null witness field is foreign to a legacy receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_receipt_field(format, witness_present, r)))]
pub fn publication_witness_field_valid(format: Option<i64>, witness_present: bool) -> bool {
    format != Some(1) || !witness_present
}

/// Record the next sequence without wrapping at the signed BSON boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_receipt_first(before, r)))]
pub fn publication_first_sequence(before: i64) -> Option<i64> {
    before.checked_add(1)
}

/// Recover a receipt only for the exact Agent creation and original request.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_receipt_request(stored, requested, fingerprint, r)))]
pub fn publication_request_matches(
    stored: (&str, &str, &str, &str),
    requested: (&str, &str, &str, &str),
    fingerprint: bool,
) -> bool {
    stored.0 == requested.0
        && stored.1 == requested.1
        && stored.2 == requested.2
        && fingerprint
        && stored.3 == requested.3
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationCoverage {
    pub agent_revision: u64,
    pub head_revision: i64,
    pub last_seq: i64,
    pub active_ordinal: i64,
}

/// A newer head can witness the receipt. At the same revision its tail
/// must be exact, and at the same ordinal its seal must be exact.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reconciled_publication_coverage(receipt, head, incarnation, seal, r)))]
pub fn publication_head_covers(
    receipt: &PublicationCoverage,
    head: &PublicationCoverage,
    incarnation: bool,
    seal: bool,
) -> bool {
    incarnation
        && receipt.agent_revision <= head.agent_revision
        && receipt.last_seq <= head.last_seq
        && receipt.head_revision <= head.head_revision
        && receipt.active_ordinal <= head.active_ordinal
        && (receipt.head_revision != head.head_revision || receipt.last_seq == head.last_seq)
        && (receipt.active_ordinal != head.active_ordinal || seal)
}

/// Only a nonzero active segment has an immediate predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reconciled_publication_predecessor(active, r)))]
pub fn publication_predecessor(active: i64) -> Option<i64> {
    if active > 0 {
        Some(active - 1)
    } else {
        None
    }
}

/// The predecessor seal belongs to this exact source and ends before or at
/// the source position from which the publication appended.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reconciled_publication_seal(observed, expected, digest, r)))]
pub fn publication_seal_matches(
    observed: (&str, &str, i64, i64),
    expected: (&str, &str, i64, i64),
    digest: bool,
) -> bool {
    observed.0 == expected.0
        && observed.1 == expected.1
        && observed.2 == expected.2
        && digest
        && observed.3 <= expected.3
}

/// Compare the receipt with the exact attempted result and number of rows.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reconciled_publication_result(revision, last, before, count, digest, r)))]
pub fn publication_result_matches(
    revision: (i64, u64),
    last: (i64, u64),
    before: i64,
    count: usize,
    digest: bool,
) -> bool {
    let Some(rows) = last.0.checked_sub(before) else {
        return false;
    };
    digest
        && revision.0 >= 0
        && revision.0 as u64 == revision.1
        && last.0 >= 0
        && last.0 as u64 == last.1
        && rows >= 0
        && rows as u128 == count as u128
}

/// A row in the original request must belong to the Agent and occupy its
/// original zero-based offset from the first new sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reconciled_publication_row(first, offset, seq, agent, r)))]
pub fn publication_row_matches(first: i64, offset: usize, seq: u64, agent: bool) -> bool {
    if !agent || offset as u128 > i64::MAX as u128 {
        return false;
    }
    match first.checked_add(offset as i64) {
        Some(row) => row >= 0 && row as u64 == seq,
        None => false,
    }
}

/// The keyed path can replay exactly one original row.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures keyed_publication_row(before, first, last, r)))]
pub fn publication_is_single_row(before: i64, first: i64, last: i64) -> bool {
    first == last && publication_first_sequence(before) == Some(last)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationHeadValues {
    pub revision: i64,
    pub last_seq: i64,
    pub active_count: i64,
    pub active_bytes: i64,
    pub lifetime_bytes: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationPositionDecision {
    Corrupt,
    Sequence,
    Advance(PublicationHeadValues),
}

/// An advance must fit the original position bounds before it can update any
/// stored counter. Sequence refusal has its original precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_position_advance(current, source, batch, maximum, r)))]
pub fn advance_publication_position(
    current: &PublicationHeadValues,
    source: SourceFormat,
    batch: (i64, i64),
    maximum: i64,
) -> PublicationPositionDecision {
    let revision = if matches!(source, SourceFormat::Legacy) {
        1
    } else {
        let Some(revision) = current.revision.checked_add(1) else {
            return PublicationPositionDecision::Corrupt;
        };
        revision
    };
    let Some(last_seq) = current.last_seq.checked_add(batch.0) else {
        return PublicationPositionDecision::Sequence;
    };
    if last_seq > maximum {
        return PublicationPositionDecision::Sequence;
    }
    let Some(active_count) = current.active_count.checked_add(batch.0) else {
        return PublicationPositionDecision::Corrupt;
    };
    let Some(active_bytes) = current.active_bytes.checked_add(batch.1) else {
        return PublicationPositionDecision::Corrupt;
    };
    let Some(lifetime_bytes) = current.lifetime_bytes.checked_add(batch.1) else {
        return PublicationPositionDecision::Corrupt;
    };
    PublicationPositionDecision::Advance(PublicationHeadValues {
        revision,
        last_seq,
        active_count,
        active_bytes,
        lifetime_bytes,
    })
}

/// The new segment starts after the last written sequence with its next ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_successor_position(ordinal, last, r)))]
pub fn publication_seal_successor(ordinal: i64, last: i64) -> Option<(i64, i64)> {
    let Some(ordinal) = ordinal.checked_add(1) else {
        return None;
    };
    let Some(start) = last.checked_add(1) else {
        return None;
    };
    Some((ordinal, start))
}

/// Permission is resolved from durable gate/admission evidence before planning.
/// Terminal publications cannot turn a normal permit into cleanup-only rolls.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RolloverPermission {
    Closed,
    Normal,
    LegacyRecovery,
    SegmentedRecovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceFormat {
    Legacy,
    Segmented,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RolloverFacts {
    pub source: SourceFormat,
    pub permission: RolloverPermission,
    pub whole_fits: bool,
    pub legacy_full: bool,
    pub active_fits: bool,
    pub batch_empty: bool,
    pub active_empty: bool,
    pub terminal: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RolloverDecision {
    Keep,
    Seal,
    Closed,
    Capacity,
    Corrupt,
}

/// Resolve the disposition before any head or seal is constructed.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_rollover_disposition(&facts, r)))]
pub fn choose_rollover(facts: RolloverFacts) -> RolloverDecision {
    let legacy = matches!(facts.source, SourceFormat::Legacy);
    if legacy && matches!(facts.permission, RolloverPermission::Closed) {
        return RolloverDecision::Closed;
    }
    if !facts.whole_fits {
        return RolloverDecision::Capacity;
    }

    let full_legacy = legacy && facts.legacy_full;
    let recovery = matches!(
        facts.permission,
        RolloverPermission::LegacyRecovery | RolloverPermission::SegmentedRecovery
    );
    let overflows = !facts.batch_empty && !facts.active_fits;
    let rollover = full_legacy || recovery || overflows;
    if recovery && (!facts.batch_empty || facts.terminal) {
        return RolloverDecision::Corrupt;
    }
    if rollover && (facts.active_empty || (!legacy && facts.terminal)) {
        return RolloverDecision::Capacity;
    }
    if rollover && matches!(facts.permission, RolloverPermission::Closed) {
        return RolloverDecision::Closed;
    }
    if rollover {
        RolloverDecision::Seal
    } else {
        RolloverDecision::Keep
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_capacity_bounds(current, batch, limits, r)))]
pub fn fits_capacity(current: (i64, i64), batch: (i64, i64), limits: (i64, i64)) -> bool {
    let Some(count) = current.0.checked_add(batch.0) else {
        return false;
    };
    let Some(bytes) = current.1.checked_add(batch.1) else {
        return false;
    };
    count <= limits.0 && bytes <= limits.1
}

/// Legacy activation begins at ordinal zero and cannot use segmented recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_source_permission(source, permission, ordinal, r)))]
pub fn rollover_source_matches(
    source: SourceFormat,
    permission: RolloverPermission,
    ordinal: i64,
) -> bool {
    match source {
        SourceFormat::Legacy => {
            ordinal == 0 && !matches!(permission, RolloverPermission::SegmentedRecovery)
        }
        SourceFormat::Segmented => !matches!(permission, RolloverPermission::LegacyRecovery),
    }
}

/// Reserve the publication namespace and protect canonical fields from dotted aliases.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_field_authority(key, shadows_canonical, r)))]
pub fn publication_field_allowed(key: &str, shadows_canonical: bool) -> bool {
    let bytes = key.as_bytes();
    let log_field = bytes.len() >= 10
        && bytes[0] == b'a'
        && bytes[1] == b'g'
        && bytes[2] == b'e'
        && bytes[3] == b'n'
        && bytes[4] == b't'
        && bytes[5] == b'_'
        && bytes[6] == b'l'
        && bytes[7] == b'o'
        && bytes[8] == b'g'
        && bytes[9] == b'_';
    proof! {
        let namespace = seq![97u8, 103u8, 101u8, 110u8, 116u8,
            95u8, 108u8, 111u8, 103u8, 95u8];
        if log_field {
            assert(bytes@.subrange(0, 10) =~= namespace);
        }
        if bytes@.len() >= 10 && bytes@.subrange(0, 10) == namespace {
            assert(bytes@[0] == namespace[0] && bytes@[1] == namespace[1]
                && bytes@[2] == namespace[2] && bytes@[3] == namespace[3]
                && bytes@[4] == namespace[4] && bytes@[5] == namespace[5]
                && bytes@[6] == namespace[6] && bytes@[7] == namespace[7]
                && bytes@[8] == namespace[8] && bytes@[9] == namespace[9]);
            assert(log_field);
        }
        assert(bytes@ == key.spec_bytes());
        assert(log_field == (key.spec_bytes().len() >= 10 && key.spec_bytes().subrange(0, 10) == namespace));
    }
    let reserved_identity = key == "_id";
    let reserved_schema = key == "document_schema_version";
    let operator = bytes.len() > 0 && bytes[0] == b'$';
    proof! {
        assert(reserved_identity == (key@ == "_id"@));
        assert(reserved_schema == (key@ == "document_schema_version"@));
        assert(operator == (key.spec_bytes().len() > 0 && key.spec_bytes()[0] == 36u8));
    }
    let allowed =
        !(shadows_canonical || reserved_identity || reserved_schema || operator || log_field);
    proof! {
        assert(publication_field_authority(key, shadows_canonical, allowed));
    }
    allowed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationSequenceField {
    Missing,
    Int64(i64),
    Other,
}

/// A supplied last sequence must use BSON Int64 and equal the planned value.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_sequence_agreement(planned, supplied, r)))]
pub fn publication_sequence(planned: u64, supplied: PublicationSequenceField) -> Option<i64> {
    if planned > i64::MAX as u64 {
        return None;
    }
    let next = planned as i64;
    match supplied {
        PublicationSequenceField::Missing => Some(next),
        PublicationSequenceField::Int64(actual) if actual == next => Some(next),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionBinding<'a> {
    pub agent_id: &'a str,
    pub incarnation: &'a str,
    pub evidence_generation: &'a str,
    pub through: i64,
    pub revision: i64,
}

/// The row and its embedded state must describe the exact captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retained_projection_binding(format, row, head, embedded, r)))]
pub fn retained_projection_matches(
    format: i64,
    row: &ProjectionBinding<'_>,
    head: &ProjectionBinding<'_>,
    embedded: u64,
) -> bool {
    format == 1
        && row.agent_id == head.agent_id
        && row.incarnation == head.incarnation
        && row.evidence_generation == head.evidence_generation
        && row.through == head.through
        && row.revision == head.revision
        && head.through >= 0
        && head.through as u64 == embedded
}

/// Retained evidence can precede the captured head, but must belong to it.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retained_evidence_binding(format, row, head, identity_matches, r)))]
pub fn retained_evidence_matches(
    format: i64,
    row: &ProjectionBinding<'_>,
    head: &ProjectionBinding<'_>,
    identity_matches: bool,
) -> bool {
    format == 1
        && identity_matches
        && row.agent_id == head.agent_id
        && row.incarnation == head.incarnation
        && row.evidence_generation == head.evidence_generation
        && row.through >= 1
        && row.through <= head.through
        && row.revision >= 1
        && row.revision <= head.revision
}

/// Tool output follows its start, while terminal evidence may occur at the start.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures tool_evidence_position(turn, start, ordinal, output, terminal, through, maximum, r)))]
pub fn tool_position_matches(
    turn: u64,
    start: u64,
    ordinal: u64,
    output: Option<u64>,
    terminal: Option<u64>,
    through: u64,
    maximum: u64,
) -> bool {
    if turn == 0 || start <= turn || start > through || through > maximum {
        return false;
    }
    let output_valid = match output {
        Some(sequence) => start < sequence && sequence <= through,
        None => true,
    };
    let terminal_valid = match terminal {
        Some(sequence) => start <= sequence && sequence <= through,
        None => true,
    };
    ordinal < start - turn && output_valid && terminal_valid
}

/// A response message follows its turn start. Other roles may share the start.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures evidence_message_position(sequence, turn, agent, through, r)))]
pub fn evidence_message_matches(sequence: u64, turn: u64, agent: bool, through: u64) -> bool {
    sequence > 0
        && sequence <= through
        && turn > 0
        && turn <= through
        && (!agent || sequence > turn)
}

/// Existing queued evidence may carry its later original consumer.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures evidence_queue_position(sequence, consumed, through, r)))]
pub fn evidence_queue_matches(sequence: u64, consumed: Option<u64>, through: u64) -> bool {
    sequence > 0
        && sequence <= through
        && match consumed {
            Some(turn) => sequence < turn && turn <= through,
            None => true,
        }
}

/// A stored request follows its epoch, and an optional turn belongs to the source.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures evidence_approval_position(epoch, request, turn, through, r)))]
pub fn evidence_approval_matches(
    epoch: u64,
    request: Option<u64>,
    turn: Option<u64>,
    through: u64,
) -> bool {
    let request_valid = match request {
        Some(sequence) => epoch < sequence && sequence <= through,
        None => true,
    };
    let turn_valid = match turn {
        Some(sequence) => sequence > 0 && sequence <= through,
        None => true,
    };
    epoch <= through && request_valid && turn_valid
}

/// The stored source entry can be the operation's first entry or a later one.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures evidence_operation_position(operation, sequence, through, r)))]
pub fn evidence_operation_matches(operation: u64, sequence: u64, through: u64) -> bool {
    operation > 0 && operation <= sequence && sequence <= through
}

/// Legacy conversion creates its first revision at ordinal zero.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures projection_delta_revision(source, ordinal, before, after, r)))]
pub fn projection_revision_matches(
    source: SourceFormat,
    ordinal: i64,
    before: i64,
    after: i64,
) -> bool {
    match source {
        SourceFormat::Legacy => ordinal == 0 && after == 1,
        SourceFormat::Segmented => before.checked_add(1) == Some(after),
    }
}

/// Both heads must describe the same interval as the two Agent aggregates and the batch.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures projection_delta_span(before, after, current, next, rows, r)))]
pub fn projection_span_matches(
    before: i64,
    after: i64,
    current: u64,
    next: u64,
    rows: i64,
) -> bool {
    if before < 0 || after < 0 {
        return false;
    }
    after - before == rows && before as u64 == current && after as u64 == next
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PROJECTION_EVIDENCE_ROWS: usize = 64 * 5;

/// The budget is applied to coalesced evidence keys.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures projection_delta_evidence_count(rows, r)))]
pub fn projection_evidence_count_fits(rows: usize) -> bool {
    rows <= MAX_PROJECTION_EVIDENCE_ROWS
}

/// An output change uses the original numeric seek key and covered source entry.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures output_evidence_seek(turn, ordinal, stored_turn, stored_ordinal, source, through, r)))]
pub fn output_seek_matches(
    turn: u64,
    ordinal: u64,
    stored_turn: Option<i64>,
    stored_ordinal: Option<i64>,
    source: u64,
    through: u64,
) -> bool {
    let expected_turn = if turn <= i64::MAX as u64 {
        Some(turn as i64)
    } else {
        None
    };
    let expected_ordinal = if ordinal <= i64::MAX as u64 {
        Some(ordinal as i64)
    } else {
        None
    };
    source <= through && stored_turn == expected_turn && stored_ordinal == expected_ordinal
}

/// An output change occupies an original turn position and an existing result item.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures output_change_ordinal_bound(ordinal, item, span, prior_items, prior_finishes, prior_deltas, next_items, r)))]
pub fn output_change_ordinal_matches(
    ordinal: u64,
    item: u64,
    span: u64,
    prior_items: u64,
    prior_finishes: u64,
    prior_deltas: u64,
    next_items: u64,
) -> bool {
    let last = prior_items as u128 + prior_finishes as u128 + prior_deltas as u128;
    ordinal < span && ordinal >= prior_items && ordinal as u128 <= last && item < next_items
}

/// A tool start appends an item. A finish without a start addresses an existing item.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures output_tool_item_transition(start, finish, empty_output, open_text, item, prior_items, r)))]
pub fn output_tool_item_matches(
    start: bool,
    finish: bool,
    empty_output: bool,
    open_text: bool,
    item: u64,
    prior_items: u64,
) -> bool {
    if start {
        empty_output && !open_text && item == prior_items
    } else {
        finish && item < prior_items
    }
}

/// The change counts each original start and finish exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures output_tool_counter_transition(start, finish, before, after, r)))]
pub fn output_tool_counters_match(
    start: bool,
    finish: bool,
    before: (u64, u64, u64),
    after: (u64, u64, u64),
) -> bool {
    let starts = if start { 1u64 } else { 0 };
    let finishes = if finish { 1u64 } else { 0 };
    before.0.checked_add(starts) == Some(after.0)
        && before.1.checked_add(starts) == Some(after.1)
        && before.2.checked_add(finishes) == Some(after.2)
}

/// A recorded output change follows an original nonzero turn start.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures output_change_source_window(turn, source, r)))]
pub fn output_change_window(turn: u64, source: u64) -> Option<(u64, u64)> {
    if turn == 0 || source <= turn {
        return None;
    }
    Some((source - 1, source - turn))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EvidenceSeekField {
    Missing,
    Int64,
    Other,
}

/// Only an output-change row uses numeric seek fields, and both must be Int64.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures evidence_seek_field_shape(output_change, turn, ordinal, r)))]
pub fn evidence_seek_fields_match(
    output_change: bool,
    turn: EvidenceSeekField,
    ordinal: EvidenceSeekField,
) -> bool {
    match (output_change, turn, ordinal) {
        (true, EvidenceSeekField::Int64, EvidenceSeekField::Int64)
        | (false, EvidenceSeekField::Missing, EvidenceSeekField::Missing) => true,
        _ => false,
    }
}

/// Lag belongs to the observed Agent and incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures projection_lag_identity(observed, captured, r)))]
pub fn projection_lag_matches(observed: (&str, &str), captured: (&str, &str)) -> bool {
    observed.0 == captured.0 && observed.1 == captured.1
}

/// A change row is immutable. A new turn cannot replace an existing turn index.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures output_original_row_admission(kind, stored, latest_turn, captured, r)))]
pub fn output_original_row_allowed(
    kind: &str,
    stored: bool,
    latest_turn: Option<u64>,
    captured: u64,
) -> bool {
    if !stored {
        return true;
    }
    if kind == "output_change" {
        return false;
    }
    if kind == "turn_output" {
        if let Some(turn) = latest_turn {
            return turn <= captured;
        }
    }
    true
}

/// Each appended source row can emit three indexed output records.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures output_planner_limits(writes, cached, r)))]
pub fn output_planner_fits(writes: usize, cached: usize) -> bool {
    writes <= 64 * 3 && cached <= 64 * 3 + 1
}

/// A queued source must still be the exact unconsumed entry.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures queued_source_evidence(requested, row, r)))]
pub fn unconsumed_queued_source(requested: u64, row: Option<(u64, Option<u64>)>) -> bool {
    match row {
        Some((stored, None)) => stored == requested,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnEvidenceObservation {
    Exact,
    Missing,
    Mismatch,
}

/// Existing turns require identical evidence. A new turn may have no prior row.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retained_turn_write_authority(observed, sequence, captured, r)))]
pub fn turn_evidence_write_allowed(
    observed: TurnEvidenceObservation,
    sequence: u64,
    captured: u64,
) -> bool {
    match observed {
        TurnEvidenceObservation::Exact => true,
        TurnEvidenceObservation::Missing => sequence > captured,
        TurnEvidenceObservation::Mismatch => false,
    }
}

/// Preparation may retain the revision or advance it while appending exactly the requested rows.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_append_binding(current_revision, revision, current, next, rows, r)))]
pub fn preparation_append_matches(
    current_revision: u64,
    revision: u64,
    current: u64,
    next: u64,
    rows: u64,
) -> bool {
    revision >= current_revision && current.checked_add(rows) == Some(next)
}

/// Storage recovery cannot publish new entries or bring the Agent to Ready.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_recovery_shape(empty, same_conversation, same_worktree, ready, r)))]
pub fn preparation_recovery_allowed(
    empty: bool,
    same_conversation: bool,
    same_worktree: bool,
    ready: bool,
) -> bool {
    empty && same_conversation && same_worktree && !ready
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationLineage<'a> {
    pub fingerprint: &'a str,
    pub creation_worktree: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
}

/// Applying a publication cannot change its Agent's creation lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_lineage_binding(current, next, r)))]
pub fn preparation_lineage_matches(
    current: &PublicationLineage<'_>,
    next: &PublicationLineage<'_>,
) -> bool {
    current.fingerprint == next.fingerprint
        && current.creation_worktree == next.creation_worktree
        && current.owner == next.owner
        && current.sandbox == next.sandbox
        && current.workspace == next.workspace
}

/// The retained projection must agree with both certified generation marks.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_generation_binding(projected, captured, r)))]
pub fn preparation_generations_match(projected: (u64, u64), captured: (u64, u64)) -> bool {
    projected.0 == captured.0 && projected.1 == captured.1
}

/// Preserve both Agent positions when they fit BSON's signed integer fields.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures admission_bson_position(revision, sequence, r)))]
pub fn admission_bson_positions(revision: u64, sequence: u64) -> Option<(i64, i64)> {
    if revision > i64::MAX as u64 || sequence > i64::MAX as u64 {
        return None;
    }
    Some((revision as i64, sequence as i64))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparationGrant {
    None,
    Activation,
    Rollover,
    Recovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparationAdmission {
    Closed,
    Conflict,
    Permitted(RolloverPermission),
}

/// Interpret the retained admission against the captured source.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_admission_matrix(source, grant, bootstrap, r)))]
pub fn classify_preparation_admission(
    source: SourceFormat,
    grant: PreparationGrant,
    bootstrap: bool,
) -> PreparationAdmission {
    match source {
        SourceFormat::Legacy => match grant {
            PreparationGrant::None => PreparationAdmission::Closed,
            PreparationGrant::Rollover => PreparationAdmission::Conflict,
            PreparationGrant::Activation => {
                PreparationAdmission::Permitted(RolloverPermission::Normal)
            }
            PreparationGrant::Recovery => {
                PreparationAdmission::Permitted(RolloverPermission::LegacyRecovery)
            }
        },
        SourceFormat::Segmented if bootstrap => PreparationAdmission::Conflict,
        SourceFormat::Segmented => match grant {
            PreparationGrant::None => PreparationAdmission::Permitted(RolloverPermission::Closed),
            PreparationGrant::Activation => PreparationAdmission::Conflict,
            PreparationGrant::Rollover => {
                PreparationAdmission::Permitted(RolloverPermission::Normal)
            }
            PreparationGrant::Recovery => {
                PreparationAdmission::Permitted(RolloverPermission::SegmentedRecovery)
            }
        },
    }
}

/// An encoded batch can only be applied to the captured Agent and head.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_batch_binding(batch, head, r)))]
pub fn publication_batch_matches(batch: (&str, &str, i64), head: (&str, &str, i64)) -> bool {
    batch.0 == head.0 && batch.1 == head.1 && batch.2 == head.2
}

/// A publication operation names its sealed prefix with an exact leaf span.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_seal_input(operation_bytes, generic, leaf_bytes, count, r)))]
pub fn publication_seal_input_allowed(
    operation_bytes: usize,
    generic: bool,
    leaf_bytes: Option<i64>,
    count: i64,
) -> bool {
    operation_bytes != 0 && operation_bytes <= 512 && generic && leaf_bytes == count.checked_mul(32)
}

/// Bound the complete append before materializing or folding any entries.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_append_count(rows, limit, r)))]
pub fn append_batch_size_fits(rows: usize, limit: usize) -> bool {
    rows <= limit
}

/// The replacement projection must retain the original Agent and evidence lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures projection_head_identity(before, after, r)))]
pub fn projection_head_identity_matches(
    before: (&str, &str, &str),
    after: (&str, &str, &str),
) -> bool {
    before.0 == after.0 && before.1 == after.1 && before.2 == after.2
}

/// Every staged generation is bound to a strictly positive writer fence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures staged_generation_fence(fence, r)))]
pub fn staged_writer_generation(fence: i64) -> Option<u64> {
    if fence <= 0 {
        None
    } else {
        Some(fence as u64)
    }
}

/// Renew after each complete source batch, including diagnostic-only rows.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures staged_source_renewal(sequence, r)))]
pub fn staged_source_batch_due(sequence: u64) -> bool {
    proof! {
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(sequence as int, 64);
    }
    sequence % BATCH_ROWS as u64 == 0
}

/// Empty retained publications still open a range with a positive read limit.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reconciled_publication_span(before, last, r)))]
pub fn retained_publication_span(before: i64, last: i64) -> Option<(u16, u16)> {
    let span = last.checked_sub(before)?;
    if span < 0 || span > u16::MAX as i64 {
        return None;
    }
    let count = span as u16;
    let limit = if count == 0 { 1 } else { count };
    Some((count, limit))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CurrentPublicationWitness {
    Select,
    KeepFirst,
    Refuse,
}

/// The first valid witness is selected. Any second row must be strictly older.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures current_publication_witness_selection(first, next, r)))]
pub fn classify_current_publication_witness(
    first: Option<i64>,
    next: i64,
) -> CurrentPublicationWitness {
    match first {
        None => CurrentPublicationWitness::Select,
        Some(first) if publication_witness_is_older(first, next) => {
            CurrentPublicationWitness::KeepFirst
        }
        Some(_) => CurrentPublicationWitness::Refuse,
    }
}

/// The persisted header binds the proof to the active source and its exact leaf span.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures active_proof_wire_fields(owner, format, revision, generic, bytes, rows, r)))]
pub fn active_proof_wire_fields_match(
    owner: bool,
    format: i64,
    revision: i64,
    generic: bool,
    bytes: Option<i64>,
    rows: i64,
) -> bool {
    owner && format == 1 && revision >= 1 && generic && bytes == rows.checked_mul(32)
}

/// The encoded append must retain consecutive, representable source positions.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures segmented_append_position(head, offset, maximum, r)))]
pub fn segmented_append_sequence(head: i64, offset: u64, maximum: i64) -> Option<i64> {
    if offset >= i64::MAX as u64 {
        return None;
    }
    let distance = offset as i64 + 1;
    let next = head.checked_add(distance)?;
    if next > maximum {
        None
    } else {
        Some(next)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NormalRolloverDecision {
    Capacity,
    Keep,
    Rollover,
}

/// Only an append which fits an empty unit can require ordinary rollover.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures normal_rollover_hint(empty, whole_fits, active_fits, r)))]
pub fn classify_normal_rollover(
    empty: bool,
    whole_fits: bool,
    active_fits: bool,
) -> NormalRolloverDecision {
    if !whole_fits {
        NormalRolloverDecision::Capacity
    } else if !empty && !active_fits {
        NormalRolloverDecision::Rollover
    } else {
        NormalRolloverDecision::Keep
    }
}

/// A point request names at least one and at most 32 distinct retained positions.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures captured_point_request(sequences@, head, r)))]
pub fn captured_point_request_allowed(sequences: &[u64], head: u64) -> bool {
    if sequences.is_empty() || sequences.len() > 32 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sequences.len(),
            1 <= sequences.len() <= 32,
            forall |i: int| 0 <= i < index ==> 1 <= #[trigger] sequences@[i] <= head,
            forall |i: int| 0 < i < index ==> sequences@[i - 1] < #[trigger] sequences@[i],
        decreases sequences.len() - index
    ))]
    while index < sequences.len() {
        let point = sequences[index];
        if point == 0 || point > head || (index != 0 && sequences[index - 1] >= point) {
            return false;
        }
        index += 1;
    }
    true
}

/// A fresh gate starts at zero; replacing policy preserves the issued fence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures rollout_gate_fence_carry(observed, r)))]
pub fn carried_gate_fence(observed: Option<i64>) -> i64 {
    match observed {
        None => 0,
        Some(fence) => fence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparationSlotGate {
    None,
    Segments,
    Recovery,
}

/// Only activation and explicit capacity recovery may acquire a preparation slot.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_slot_gate_kind(grant, r)))]
pub fn preparation_slot_gate(grant: PreparationGrant) -> PreparationSlotGate {
    match grant {
        PreparationGrant::Activation => PreparationSlotGate::Segments,
        PreparationGrant::Recovery => PreparationSlotGate::Recovery,
        PreparationGrant::None | PreparationGrant::Rollover => PreparationSlotGate::None,
    }
}

/// A retained permit authorizes exactly its admission's gate, holder and fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures preparation_permit_binding(gate, holder, fingerprint, r)))]
pub fn preparation_permit_matches(gate: bool, holder: (&str, &str), fingerprint: bool) -> bool {
    gate && holder.0 == holder.1 && fingerprint
}

/// The fully serialized BSON seal must fit the retained record cap.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publication_seal_size(bytes, cap, r)))]
pub fn publication_seal_size_fits(bytes: usize, cap: usize) -> bool {
    bytes <= cap
}
