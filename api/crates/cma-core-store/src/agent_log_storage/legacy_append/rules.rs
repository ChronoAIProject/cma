//! Which legacy append keeps its proof, and when it fits the retained log.

use crate::agent_log_reader_rules::{legacy_append_fits, legacy_append_sequence};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A changed head is repaired by the next append. Its stored proof is not even decoded.
#[cfg_attr(verus_keep_ghost, verus_spec(candidate =>
    requires append_carry_source_answers_once(head, next_head, parse),
    ensures append_carry_source_rule(head, next_head, parse, candidate),
))]
pub fn carry_source<P, E, F>(head: u64, next_head: u64, parse: F) -> Result<Option<P>, E>
where
    F: FnOnce() -> Result<Option<P>, E>,
{
    if head != next_head {
        return Ok(None);
    }
    parse()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CarriedProof<'a, H> {
    pub revision: u64,
    pub head: u64,
    pub through: u64,
    pub history: &'a H,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CarriedAgent<'a, H, C> {
    pub revision: u64,
    pub head: u64,
    pub history: &'a H,
    pub conversation: &'a C,
}

/// A revision-only change carries the proof of exactly this head, history and conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(carried =>
    requires append_carry_proof_answers_once(&proof, &current, &next, same_history, same_conversation),
    ensures append_carry_proof_rule(&proof, &current, &next, same_history, same_conversation, carried),
))]
pub fn carries_proof<'a, H, C, G, D>(
    proof: CarriedProof<'a, H>,
    current: CarriedAgent<'a, H, C>,
    next: CarriedAgent<'a, H, C>,
    same_history: G,
    same_conversation: D,
) -> bool
where
    G: Fn(&'a H, &'a H) -> bool,
    D: Fn(&'a C, &'a C) -> bool,
{
    proof.revision == current.revision
        && proof.head == current.head
        && proof.through == current.head
        && next.head == current.head
        && same_history(proof.history, current.history)
        && same_history(current.history, next.history)
        && same_conversation(current.conversation, next.conversation)
}

/// Each new row belongs to this Agent and follows the retained head without a gap.
#[cfg_attr(verus_keep_ghost, verus_spec(follows => ensures
    append_row_rule(owner, agent, sequence, head, offset, follows),
))]
pub fn append_row(owner: &str, agent: &str, sequence: u64, head: u64, offset: u64) -> bool {
    match legacy_append_sequence(head, offset) {
        Some(expected) => owner == agent && sequence == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowCharge {
    /// One row is larger than a stored document may be.
    Oversized,
    Overflow,
    Charged(usize),
}

/// Refuse an oversized row before it is added to the pending bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(charge => ensures
    append_row_charge_rule(pending, size, maximum, charge),
))]
pub fn charge_append(pending: usize, size: usize, maximum: usize) -> RowCharge {
    if size > maximum {
        return RowCharge::Oversized;
    }
    match pending.checked_add(size) {
        Some(total) => RowCharge::Charged(total),
        None => RowCharge::Overflow,
    }
}

/// An empty append needs no room. Any other must fit both limits with the retained log.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    append_admission_rule(retained, pending, limits, admitted),
))]
pub fn admits_append(retained: (u64, usize), pending: (u64, usize), limits: (u64, usize)) -> bool {
    pending.0 == 0 || legacy_append_fits(retained, pending, limits)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppendTip {
    Overflow,
    /// The checkpoint does not end at the new head.
    Uncovered,
    Head(u64),
}

/// The new proof ends at the last appended row, and its checkpoint ends there too.
#[cfg_attr(verus_keep_ghost, verus_spec(tip => ensures append_tip_rule(head, rows, through, tip)))]
pub fn append_tip(head: u64, rows: u64, through: u64) -> AppendTip {
    match head.checked_add(rows) {
        None => AppendTip::Overflow,
        Some(next) if next == through => AppendTip::Head(next),
        Some(_) => AppendTip::Uncovered,
    }
}

/// The proof keeps the digest of the last appended row, or the retained one without a row.
#[cfg_attr(verus_keep_ghost, verus_spec(digest =>
    requires append_digest_answers_once(last, hash),
    ensures append_digest_rule(last, retained, hash, digest),
))]
pub fn append_digest<'a, R, D, F: Fn(&'a R) -> D>(last: Option<&'a R>, retained: D, hash: F) -> D {
    match last {
        Some(row) => hash(row),
        None => retained,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REOPEN_ROWS: u64 = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REOPEN_BYTES: usize = 524_288;

/// Reopening needs room for its own rows below the normal limits.
#[cfg_attr(verus_keep_ghost, verus_spec(room => ensures append_reopen_rule(retained, limits, room)))]
pub fn reopen_fits(retained: (u64, usize), limits: (u64, usize)) -> bool {
    legacy_append_fits(retained, (REOPEN_ROWS, REOPEN_BYTES), limits)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredLog<H> {
    pub entries: u64,
    pub bytes: usize,
    pub hash: H,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IntegrityRecord<H> {
    pub head_seq: u64,
    pub entry_count: u64,
    pub encoded_bytes: usize,
    pub head_hash: H,
    pub revision: u64,
    pub history: H,
}

/// Rule — The proof of a whole log ends at its last entry and is bound to one revision and one history.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures append_integrity_rule(measured, revision, history, record)))]
pub fn integrity_record<H>(
    measured: MeasuredLog<H>,
    revision: u64,
    history: H,
) -> IntegrityRecord<H> {
    IntegrityRecord {
        head_seq: measured.entries,
        entry_count: measured.entries,
        encoded_bytes: measured.bytes,
        head_hash: measured.hash,
        revision,
        history,
    }
}
