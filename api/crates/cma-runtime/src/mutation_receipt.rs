//! SQLite receipt states and the actions authorized by each transition.
use crate::admission::{Descendants, JournalStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mutation_receipt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Completed,
    Failed(&'a str, &'a str),
    PreBindingRefused(&'a str, &'a str),
    Indeterminate(&'a str, &'a str),
}

/// An indeterminate outcome stays outside both terminal states.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outcome_state_rule(outcome, result)))]
pub fn outcome_state(outcome: Outcome<'_>) -> i64 {
    match outcome {
        Outcome::Completed => 2,
        Outcome::Indeterminate(..) => 4,
        _ => 3,
    }
}

/// Map each operation record to its persisted SQL status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_state_rule(status, result)))]
pub fn journal_state(status: JournalStatus) -> i64 {
    match status {
        JournalStatus::Started => 1,
        JournalStatus::Completed => 2,
        JournalStatus::Failed => 3,
        JournalStatus::Indeterminate => 4,
    }
}

/// A reserved operation without a record must still have status zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_status_rule(persisted, decoded, result)))]
pub fn stored_status(persisted: i64, decoded: Option<i64>) -> bool {
    persisted
        == match decoded {
            Some(value) => value,
            None => 0,
        }
}

/// A missing ring payload carries no state claim. Every present payload must agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_outcome_rule(state, decoded, result)))]
pub fn retained_outcome(state: i64, decoded: Option<i64>) -> bool {
    match decoded {
        Some(value) => state == value,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayCheck {
    Accept,
    Reject,
    CompareReceipt,
    CompareProvenance,
}

/// Allow a recorded pre-binding refusal to replay as the same plain failure only in that direction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finish_check_rule(prior, next, result)))]
pub fn finish_check(prior: Outcome<'_>, next: Outcome<'_>) -> ReplayCheck {
    use Outcome::*;
    match (prior, next) {
        (Completed, Completed) => ReplayCheck::CompareReceipt,
        (PreBindingRefused(c, d), PreBindingRefused(n, t)) if c == n && d == t => {
            ReplayCheck::CompareProvenance
        }
        (Failed(c, d), Failed(n, t))
        | (PreBindingRefused(c, d), Failed(n, t))
        | (Indeterminate(c, d), Indeterminate(n, t)) => {
            if c == n && d == t {
                ReplayCheck::Accept
            } else {
                ReplayCheck::Reject
            }
        }
        _ => ReplayCheck::Reject,
    }
}

/// Only a started record permits a new effect or completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures started_receipt_rule(state, result)))]
pub fn started_receipt(state: i64) -> bool {
    state == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    ComparePrior,
    Persist,
    RankAndEvict,
    RankUnblockAndEvict,
}

/// Compare prior evidence on retries. Rank before writing a terminal outcome, unblock only a successful activation, then evict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_plan_rule(state, incoming, descendants, result)))]
pub fn completion_plan(state: i64, incoming: i64, descendants: Descendants) -> Completion {
    if state != 1 {
        return Completion::ComparePrior;
    }
    match incoming {
        2 if matches!(descendants, Descendants::ActivateOnSuccess) => {
            Completion::RankUnblockAndEvict
        }
        2 | 3 => Completion::RankAndEvict,
        _ => Completion::Persist,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoded {
    Identity,
    Outcome,
}

/// Allow up to 64 KiB for a stored identity and up to 1 MiB for an encoded outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fits_column_rule(column, length, result)))]
pub fn fits_column(column: Encoded, length: usize) -> bool {
    let capacity = match column {
        Encoded::Identity => 65_536,
        Encoded::Outcome => 1024 * 1024,
    };
    length <= capacity
}

/// Bound detail by Unicode scalar count and accept only lowercase ASCII letters, digits and underscores in the code.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_fields_rule(code, detail_chars, result)))]
pub fn failure_fields(code: &[u8], detail_chars: usize) -> bool {
    if code.is_empty() || code.len() > 128 || detail_chars > 1024 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= code@.len() <= 128, index <= code@.len(), detail_chars <= 1024,
            forall|i: int| 0 <= i < index ==> code_byte(#[trigger] code@[i]),
        decreases code@.len() - index,
    ))]
    while index < code.len() {
        if !matches!(code[index], b'a'..=b'z' | b'0'..=b'9' | b'_') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetAction {
    Historical,
    Reserve,
    Reject,
    Finish,
}

/// Version two delegates both writes to historical accounting. Other versions refuse a non-normal completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_action_rule(version, finishing, result)))]
pub fn budget_action(version: i64, finishing: Option<bool>) -> BudgetAction {
    if version == 2 {
        return BudgetAction::Historical;
    }
    match finishing {
        None => BudgetAction::Reserve,
        Some(true) => BudgetAction::Finish,
        Some(false) => BudgetAction::Reject,
    }
}

/// Exactly one pending row must be debited before pruning the scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debit_applied_rule(rows, result)))]
pub fn debit_applied(rows: usize) -> bool {
    rows == 1
}

/// A decoded operation must belong to the indexed ID and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_operation_key_rule(stored_id, requested_id, stored_scope, requested_scope, result)))]
pub fn indexed_operation_key(
    stored_id: &str,
    requested_id: &str,
    stored_scope: u64,
    requested_scope: u64,
) -> bool {
    stored_id == requested_id && stored_scope == requested_scope
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FenceView<'a> {
    pub store_id: &'a str,
    pub generation: u64,
    pub workspace_id: &'a str,
    pub slot_id: &'a str,
    pub operation: &'a str,
    pub fenced_at: u64,
    pub originating_fence: u64,
    pub sandbox_barrier: i64,
    pub workspace_barrier: i64,
    pub admission_rank: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_fence_rule(a, b, result)))]
pub fn same_fence(a: FenceView<'_>, b: FenceView<'_>) -> bool {
    a.store_id == b.store_id
        && a.generation == b.generation
        && a.workspace_id == b.workspace_id
        && a.slot_id == b.slot_id
        && a.operation == b.operation
        && a.fenced_at == b.fenced_at
        && a.originating_fence == b.originating_fence
        && a.sandbox_barrier == b.sandbox_barrier
        && a.workspace_barrier == b.workspace_barrier
        && a.admission_rank == b.admission_rank
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecordView<'a> {
    pub version: u32,
    pub sandbox_id: &'a str,
    pub runtime_generation: Option<u64>,
    pub operation_id: &'a str,
    pub request_sha256: &'a str,
    pub payload_sha256: &'a str,
    pub status: i64,
    pub failure: Option<(&'a str, &'a str, bool)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_record_rule(a, b, result)))]
pub fn same_record(a: RecordView<'_>, b: RecordView<'_>) -> bool {
    a.version == b.version
        && a.sandbox_id == b.sandbox_id
        && a.runtime_generation == b.runtime_generation
        && a.operation_id == b.operation_id
        && a.request_sha256 == b.request_sha256
        && a.payload_sha256 == b.payload_sha256
        && a.status == b.status
        && match (a.failure, b.failure) {
            (None, None) => true,
            (Some((c, d, r)), Some((x, y, s))) => c == x && d == y && r == s,
            _ => false,
        }
}
