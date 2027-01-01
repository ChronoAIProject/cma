//! How a dormant legacy log is audited one bounded page at a time.

use crate::{
    agent_log_reader_rules::{
        inactivity_position_current, inactivity_progress_valid, InactivityProgressShape,
    },
    agent_log_storage::legacy_proof::rules::{same_digest, zero_digest},
};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredAudit<'a> {
    pub revision: u64,
    pub head: u64,
    pub through: u64,
    pub bytes: usize,
    pub lineage: &'a [u8],
    pub tail: &'a [u8],
    pub state: AuditState,
}

/// Stored progress is a bounded prefix of the same history. An empty one has no size and no digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    log_audit_progress_rule(stored, lineage@, current, limits, valid),
))]
pub fn stored_audit_valid(
    stored: &StoredAudit<'_>,
    lineage: &[u8],
    current: (u64, u64),
    limits: (u64, usize),
) -> bool {
    inactivity_progress_valid(
        &InactivityProgressShape {
            revision: stored.revision,
            head: stored.head,
            through: stored.through,
            bytes: stored.bytes,
            lineage_matches: same_digest(stored.lineage, lineage),
            zero_tail: zero_digest(stored.tail),
            certified: matches!(stored.state, AuditState::Certified),
        },
        current,
        limits,
    )
}

/// Progress of another revision or head starts again. Current progress resumes only with the exact
/// digest of the proof stored now, or when both have none.
#[cfg_attr(verus_keep_ghost, verus_spec(resumed =>
    requires log_audit_resume_answers_once(stored, current, digest),
    ensures log_audit_resume_rule(stored, current, tag, digest, resumed),
))]
pub fn resumes_audit<const N: usize, E, F: FnOnce() -> Result<Option<[u8; N]>, E>>(
    stored: (u64, u64),
    current: (u64, u64),
    tag: Option<&[u8; N]>,
    digest: F,
) -> Result<bool, E> {
    if !inactivity_position_current(stored, current) {
        return Ok(false);
    }
    match digest() {
        Ok(Some(found)) => Ok(match tag {
            Some(tag) => same_digest(tag.as_slice(), found.as_slice()),
            None => false,
        }),
        Ok(None) => Ok(tag.is_none()),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(rename = "Preparation", rename_all = "snake_case")
)]
pub enum AuditState {
    Pending,
    Certified,
    ByteLimit,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ActivityProof<P> {
    Missing,
    Preparing,
    ByteLimit,
    /// The certified last row may be read.
    Read(P),
}

/// Only a certified audit answers for the last activity of its Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures log_audit_activity_rule(stored, answer)))]
pub fn activity_proof<P>(stored: Option<(P, AuditState)>) -> ActivityProof<P> {
    match stored {
        None => ActivityProof::Missing,
        Some((_, AuditState::Pending)) => ActivityProof::Preparing,
        Some((_, AuditState::ByteLimit)) => ActivityProof::ByteLimit,
        Some((progress, AuditState::Certified)) => ActivityProof::Read(progress),
    }
}

/// An empty log or one above the physical maximum is not audited.
#[cfg_attr(verus_keep_ghost, verus_spec(permitted => ensures
    log_audit_head_rule(head, maximum, permitted),
))]
pub fn permits_audit(head: u64, maximum: u64) -> bool {
    head != 0 && head <= maximum
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AuditStep<P> {
    Start,
    Resume(P),
    Finished(P),
}

/// A finished audit is returned unchanged. A pending one continues after its last row.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures log_audit_step_rule(stored, step)))]
pub fn audit_step<P>(stored: Option<(P, AuditState)>) -> AuditStep<P> {
    match stored {
        None => AuditStep::Start,
        Some((progress, AuditState::Pending)) => AuditStep::Resume(progress),
        Some((progress, _)) => AuditStep::Finished(progress),
    }
}

/// The stored proof is read only when its last row fits one page. An empty proof has no row.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    log_audit_proof_read_rule(tail_size, budget, read),
))]
pub fn reads_stored_proof(tail_size: Option<usize>, budget: usize) -> bool {
    match tail_size {
        Some(size) => size <= budget,
        None => true,
    }
}

/// The position after which a page or a stored proof has a row. Zero names no row.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures log_audit_position_rule(sequence, row)))]
pub fn audited_position(sequence: u64) -> Option<u64> {
    if sequence > 0 {
        Some(sequence)
    } else {
        None
    }
}

/// Measured rows follow one another without a gap.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    log_audit_size_row_rule(previous, observed, next),
))]
pub fn next_size_row(previous: u64, observed: Option<u64>) -> Option<u64> {
    match (previous.checked_add(1), observed) {
        (Some(next), Some(row)) if row == next => Some(next),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditPage {
    /// The next row alone is larger than a page.
    TooLarge,
    Rows(usize),
}

/// A page takes the longest run of measured rows that fits its byte budget.
#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures log_audit_page_rule(sizes@, budget, page)))]
pub fn audit_page(sizes: &[usize], budget: usize) -> AuditPage {
    if !sizes.is_empty() && sizes[0] > budget {
        return AuditPage::TooLarge;
    }
    let mut remaining = budget;
    let mut rows = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant rows <= sizes.len(), remaining <= budget,
            sizes.len() == 0 || sizes@[0] <= budget,
            rows == 0 ==> remaining == budget,
            measured_bytes(sizes@.take(rows as int)) == budget - remaining,
        decreases sizes.len() - rows,
    ))]
    while rows < sizes.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(sizes@.take(rows as int + 1).drop_last() =~= sizes@.take(rows as int)); }
        if sizes[rows] > remaining {
            return AuditPage::Rows(rows);
        }
        remaining -= sizes[rows];
        rows += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(sizes@.take(rows as int) =~= sizes@); }
    AuditPage::Rows(rows)
}

/// The first and last position of the next page.
#[cfg_attr(verus_keep_ghost, verus_spec(interval => ensures
    log_audit_interval_rule(through, rows, interval),
))]
pub fn page_interval(through: u64, rows: u64) -> Option<(u64, u64)> {
    if rows == 0 {
        return None;
    }
    match through.checked_add(rows) {
        Some(last) => Some((through + 1, last)),
        None => None,
    }
}

/// The audit is certified exactly when it reaches the recorded head.
#[cfg_attr(verus_keep_ghost, verus_spec(finished => ensures
    log_audit_finish_rule(through, head, finished),
))]
pub fn finishes_audit(through: u64, head: u64) -> bool {
    through == head
}

/// The Agent row of exactly this audit must have taken the new progress.
#[cfg_attr(verus_keep_ghost, verus_spec(saved => ensures log_audit_save_rule(matched, saved)))]
pub fn progress_saved(matched: u64) -> bool {
    matched == 1
}

/// The last audited row is downloaded only within the caller's remaining bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures
    log_audit_allowance_rule(allowance, size, left),
))]
pub fn anchor_allowance(allowance: usize, size: usize) -> Option<usize> {
    allowance.checked_sub(size)
}

/// A downloaded row still has the measured length and, for the last audited row, its digest.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires log_audit_measured_answers_once(size, measured, digests, equal),
    ensures log_audit_measured_rule(size, measured, digests, equal, same),
))]
pub fn measured_row<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    size: usize,
    measured: usize,
    digests: Option<(&'a D, &'a D)>,
    equal: F,
) -> bool {
    if size != measured {
        return false;
    }
    match digests {
        Some((stored, expected)) => equal(stored, expected),
        None => true,
    }
}

/// An audited row belongs to its Agent and stands at the expected position.
#[cfg_attr(verus_keep_ghost, verus_spec(audited => ensures
    log_audit_row_rule(owner, agent, sequence, expected, audited),
))]
pub fn audited_row(owner: &str, agent: &str, sequence: u64, expected: u64) -> bool {
    owner == agent && sequence == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct AuditStart<const N: usize> {
    pub revision: u64,
    pub head: u64,
    pub through: u64,
    pub bytes: usize,
    pub tail: [u8; N],
    pub state: AuditState,
}

/// Rule — An audit starts before the first row of the observed revision and head, with no size, no digest and nothing certified.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures log_audit_start_rule(current, start)))]
pub fn audit_start<const N: usize>(current: (u64, u64)) -> AuditStart<N> {
    AuditStart {
        revision: current.0,
        head: current.1,
        through: 0,
        bytes: 0,
        tail: [0; N],
        state: AuditState::Pending,
    }
}
