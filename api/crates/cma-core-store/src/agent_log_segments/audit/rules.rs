//! Which source rows one audit unit covers, and when its evidence may be promoted and installed.

use super::super::active_proof::prepare_command::rules::CommitDisposition;
use super::progress_rules::AuditStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Evidence rows in one transaction, and source rows between two lease renewals.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AUDIT_ROWS: usize = 128;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const BATCH_BYTES: usize = 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const EVIDENCE_BYTES: usize = 256 * 1024;

/// Only an acknowledged commit advances an audit. Any other outcome is resumed under the same ID.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures
    agent_log_audit_commit_rule(disposition, confirmed),
))]
pub fn commit_confirmed(disposition: CommitDisposition) -> bool {
    matches!(disposition, CommitDisposition::Committed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnitStart {
    Settled,
    Collect,
    Promote,
}

/// A validated unit resumes at its promotion and never folds its source again.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures
    agent_log_audit_unit_start_rule(running, promoting, start),
))]
pub fn unit_start(running: bool, promoting: bool) -> UnitStart {
    if !running {
        UnitStart::Settled
    } else if promoting {
        UnitStart::Promote
    } else {
        UnitStart::Collect
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnitResult {
    Promoted,
    Corrupt,
    SequenceConflict,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnitReport {
    Progress,
    Quarantine,
    Failure,
}

/// Damaged source ends the audit as corrupt. A refused or failed write leaves it resumable.
#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures
    agent_log_audit_unit_report_rule(result, report),
))]
pub fn unit_report(result: UnitResult) -> UnitReport {
    match result {
        UnitResult::Promoted => UnitReport::Progress,
        UnitResult::Corrupt | UnitResult::SequenceConflict => UnitReport::Quarantine,
        UnitResult::Failed => UnitReport::Failure,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LogPosition<'a, H> {
    pub incarnation: &'a str,
    pub revision: i64,
    pub last: i64,
    pub ordinal: i64,
    pub head: &'a H,
}

/// The next unit reads the captured log or a later state of the same incarnation. At an unchanged
/// revision the whole head is equal.
#[cfg_attr(verus_keep_ghost, verus_spec(follows =>
    requires forall |left: &'a H, right: &'a H| #[trigger] equal.requires((left, right)),
    ensures agent_log_audit_snapshot_rule(current, captured, equal, follows),
))]
pub fn snapshot_follows<'a, H, F: Fn(&'a H, &'a H) -> bool>(
    current: LogPosition<'a, H>,
    captured: LogPosition<'a, H>,
    equal: F,
) -> bool {
    current.incarnation == captured.incarnation
        && current.revision >= captured.revision
        && current.last >= captured.last
        && current.ordinal >= captured.ordinal
        && (current.revision != captured.revision || equal(current.head, captured.head))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CheckedPrefix {
    pub next_ordinal: i64,
    pub entries: i64,
    pub bytes: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UnitHead<'a, D> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub ordinal: i64,
    pub first: i64,
    pub last: i64,
    pub bytes: i64,
    pub previous: &'a D,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UnitSeal<'a, D> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub ordinal: i64,
    pub first: i64,
    pub last: i64,
    pub bytes: i64,
    pub prefix_bytes: i64,
    pub previous: &'a D,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UnitBounds {
    pub first: i64,
    pub last: i64,
    pub bytes: i64,
    pub tail: bool,
}

/// A unit is the next seal, or the active tail once every seal is checked. It extends the checked
/// prefix without a gap, under the digest that prefix ended with.
#[cfg_attr(verus_keep_ghost, verus_spec(bounds =>
    requires forall |left: &'a D, right: &'a D| #[trigger] equal.requires((left, right)),
    ensures agent_log_audit_bounds_rule(prefix, checked, head, seal, maximum, equal, bounds),
))]
pub fn unit_bounds<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    prefix: CheckedPrefix,
    checked: &'a D,
    head: UnitHead<'a, D>,
    seal: Option<UnitSeal<'a, D>>,
    maximum: i64,
    equal: F,
) -> Option<UnitBounds> {
    let first = prefix.entries.checked_add(1)?;
    let bounds = match seal {
        Some(seal) => {
            let total = prefix.bytes.checked_add(seal.bytes)?;
            if prefix.next_ordinal >= head.ordinal
                || seal.agent != head.agent
                || seal.incarnation != head.incarnation
                || seal.ordinal != prefix.next_ordinal
                || total != seal.prefix_bytes
                || !equal(seal.previous, checked)
            {
                return None;
            }
            UnitBounds {
                first: seal.first,
                last: seal.last,
                bytes: seal.bytes,
                tail: false,
            }
        }
        None => {
            if prefix.next_ordinal != head.ordinal || !equal(head.previous, checked) {
                return None;
            }
            UnitBounds {
                first: head.first,
                last: head.last,
                bytes: head.bytes,
                tail: true,
            }
        }
    };
    if bounds.first != first || bounds.last < prefix.entries {
        return None;
    }
    let entries = bounds.last.checked_sub(prefix.entries)?;
    if entries > maximum {
        return None;
    }
    Some(bounds)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SealStep {
    Refuse,
    Tail,
    Read,
}

/// A captured log has no seal at or after its active ordinal, whatever the next unit is. Without
/// one, the next unit is the active tail at that ordinal and a stored seal before it.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures
    agent_log_audit_seal_step_rule(extra, next, active, step),
))]
pub fn seal_step<D>(extra: Option<&D>, next: i64, active: i64) -> SealStep {
    if extra.is_some() {
        SealStep::Refuse
    } else if next == active {
        SealStep::Tail
    } else {
        SealStep::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UnitRow<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub creation: bool,
}

/// Rows arrive without a gap, belong to this Agent, and only the first row creates it.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    agent_log_audit_row_rule(agent, row, next, last, admitted),
))]
pub fn unit_row(agent: &str, row: UnitRow<'_>, next: i64, last: i64) -> bool {
    row.agent == agent
        && next >= 0
        && row.sequence == next as u64
        && next <= last
        && (next == 1) == row.creation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct QueuedFact {
    pub sequence: u64,
    pub consumed_by: Option<u64>,
}

/// A turn consumes an earlier queued message once.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    agent_log_audit_consumption_rule(owner, fact, entry, admitted),
))]
pub fn queued_consumption(owner: u64, fact: Option<QueuedFact>, entry: u64) -> bool {
    match fact {
        Some(fact) => fact.sequence == owner && fact.consumed_by.is_none() && owner < entry,
        None => false,
    }
}

/// A message still waiting in the aggregate has a fact without a consumer.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures
    agent_log_audit_queued_fact_rule(sequence, waiting, fact, current),
))]
pub fn queued_fact_current(sequence: u64, waiting: bool, fact: Option<QueuedFact>) -> bool {
    match fact {
        Some(fact) => fact.sequence == sequence && (!waiting || fact.consumed_by.is_none()),
        None => false,
    }
}

/// The payload digest exists only for a message of the owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QueuedSource<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub payload: Option<&'a str>,
}

/// The aggregate names exactly the retained owner message and its payload digest.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    agent_log_audit_queued_source_rule(agent, sequence, payload, row, matches),
))]
pub fn queued_source_matches(
    agent: &str,
    sequence: u64,
    payload: &str,
    row: QueuedSource<'_>,
) -> bool {
    row.agent == agent
        && row.sequence == sequence
        && match row.payload {
            Some(observed) => observed == payload,
            None => false,
        }
}

/// Renew after a full batch of source rows, or when half of the lease is used.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures
    agent_log_audit_renewal_rule(first, next, now, expires, due),
))]
pub fn renewal_due(first: i64, next: i64, now: i64, expires: i64) -> bool {
    let full = match next.checked_sub(first) {
        Some(passed) if passed >= 0 => (passed as u64 + 1) % (AUDIT_ROWS as u64) == 0,
        _ => true,
    };
    full || match expires.checked_sub(15_000) {
        Some(half) => now >= half,
        None => true,
    }
}

/// A unit is complete only at its exact row count and size.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
    agent_log_audit_complete_rule(next, bytes, unit, complete),
))]
pub fn unit_complete(next: i64, bytes: i64, unit: UnitBounds) -> bool {
    match unit.last.checked_add(1) {
        Some(end) => next == end && bytes == unit.bytes,
        None => false,
    }
}

/// The checked prefix after this unit. The active tail must reach the captured totals.
#[cfg_attr(verus_keep_ghost, verus_spec(checkpoint => ensures
    agent_log_audit_checkpoint_rule(prefix, unit, bytes, through, lifetime, checkpoint),
))]
pub fn unit_checkpoint(
    prefix: CheckedPrefix,
    unit: UnitBounds,
    bytes: i64,
    through: i64,
    lifetime: i64,
) -> Option<CheckedPrefix> {
    let total = prefix.bytes.checked_add(bytes)?;
    if unit.tail && (unit.last != through || total != lifetime) {
        return None;
    }
    Some(CheckedPrefix {
        next_ordinal: prefix.next_ordinal.checked_add(1)?,
        entries: unit.last,
        bytes: total,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IndexPosition {
    pub turn: u64,
    pub through: u64,
}

/// The output index resumes only for the latest turn, at the end of the checked prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(resumes => ensures
    agent_log_audit_index_rule(turn, entries, index, resumes),
))]
pub fn index_resumes(turn: u64, entries: i64, index: Option<IndexPosition>) -> bool {
    match index {
        Some(index) => index.turn == turn && entries >= 0 && index.through == entries as u64,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ToolRecord<'a, T> {
    Absent,
    Tool(&'a T),
    Foreign,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ToolChoice<'a, T> {
    Uncalled,
    Absent,
    Stored(&'a T),
    Refused,
}

/// A row naming a tool call receives its stored state, or its proved absence.
#[cfg_attr(verus_keep_ghost, verus_spec(choice => ensures
    agent_log_audit_tool_rule(called, record, choice),
))]
pub fn tool_choice<T>(called: bool, record: ToolRecord<'_, T>) -> ToolChoice<'_, T> {
    match record {
        ToolRecord::Foreign => ToolChoice::Refused,
        ToolRecord::Tool(tool) if called => ToolChoice::Stored(tool),
        ToolRecord::Absent if called => ToolChoice::Absent,
        _ => ToolChoice::Uncalled,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BatchPush {
    Refused,
    Full,
    Admitted(usize),
}

/// A replacement keeps its row and returns its old size. An oversized row never enters a batch.
#[cfg_attr(verus_keep_ghost, verus_spec(push => ensures
    agent_log_audit_batch_rule(rows, used, previous, size, push),
))]
pub fn batch_push(rows: usize, used: usize, previous: Option<usize>, size: usize) -> BatchPush {
    if size > EVIDENCE_BYTES {
        return BatchPush::Refused;
    }
    let old = match previous {
        Some(old) => old,
        None => 0,
    };
    let Some(kept) = used.checked_sub(old) else {
        return BatchPush::Refused;
    };
    let Some(total) = kept.checked_add(size) else {
        return BatchPush::Refused;
    };
    if total > BATCH_BYTES || (previous.is_none() && rows == AUDIT_ROWS) {
        BatchPush::Full
    } else {
        BatchPush::Admitted(total)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PromotionStep {
    Continue,
    Release,
    Complete,
}

/// The checked prefix advances with the last evidence batch, and the audit completes with the tail.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures
    agent_log_audit_promotion_step_rule(exhausted, tail, step),
))]
pub fn promotion_step(exhausted: bool, tail: bool) -> PromotionStep {
    if !exhausted {
        PromotionStep::Continue
    } else if tail {
        PromotionStep::Complete
    } else {
        PromotionStep::Release
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallStart {
    Installed,
    Ready,
    Refused,
}

/// An installed audit reports again without writing. Only a complete, unleased one installs.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures
    agent_log_audit_install_start_rule(status, expires, staged, start),
))]
pub fn install_start(status: AuditStatus, expires: i64, staged: bool) -> InstallStart {
    match status {
        AuditStatus::Installed => InstallStart::Installed,
        AuditStatus::Complete if expires == 0 && !staged => InstallStart::Ready,
        _ => InstallStart::Refused,
    }
}

/// Install only over the exact Agent and head that the audit captured.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    requires
        forall |left: &'a A, right: &'a A| #[trigger] same_agent.requires((left, right)),
        forall |left: &'a H, right: &'a H| #[trigger] same_head.requires((left, right)),
    ensures agent_log_audit_install_current_rule(agents, heads, same_agent, same_head, current),
))]
pub fn install_current<'a, A, H, F: Fn(&'a A, &'a A) -> bool, G: Fn(&'a H, &'a H) -> bool>(
    agents: (&'a A, &'a A),
    heads: (&'a H, &'a H),
    same_agent: F,
    same_head: G,
) -> bool {
    same_agent(agents.0, agents.1) && same_head(heads.0, heads.1)
}

/// The checked prefix covers every unit, row and byte of the current head.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures
    agent_log_audit_install_coverage_rule(prefix, last, lifetime, ordinal, covered),
))]
pub fn install_covers(prefix: CheckedPrefix, last: i64, lifetime: i64, ordinal: i64) -> bool {
    prefix.entries == last
        && prefix.bytes == lifetime
        && match ordinal.checked_add(1) {
            Some(next) => prefix.next_ordinal == next,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredRecord {
    Progress,
    Projection,
}

/// Both control records stay well below the document limit of the database.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures
    agent_log_audit_record_size_rule(record, size, fits),
))]
pub fn record_fits(record: StoredRecord, size: usize) -> bool {
    match record {
        StoredRecord::Progress => size <= 1024 * 1024,
        StoredRecord::Projection => size <= 256 * 1024,
    }
}
