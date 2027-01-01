//! Indexed selection and custody of retained Sandbox reopen history.

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECEIPT: &str = "retained_reopen_receipt";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const KEY: &str = "retained_reopen_receipt.key_sha256";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REVISION: &str = "retained_reopen_receipt.accepted.revision";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const KEY_INDEX: &str = "sandbox_reopen_key_v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REVISION_INDEX: &str = "sandbox_reopen_revision_v1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HistoryIndex {
    pub name: &'static str,
    pub keys: [(&'static str, i32); 2],
    pub unique: bool,
    pub partial: &'static str,
}

/// Rule — Index the original receipt key in ascending order and accepted revision in descending order.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures reopen_history_indexes_rule(plan)))]
pub fn reopen_history_indexes() -> [HistoryIndex; 2] {
    [
        HistoryIndex {
            name: KEY_INDEX,
            keys: [("sandbox_id", 1), (KEY, 1)],
            unique: true,
            partial: RECEIPT,
        },
        HistoryIndex {
            name: REVISION_INDEX,
            keys: [("sandbox_id", 1), (REVISION, -1)],
            unique: true,
            partial: RECEIPT,
        },
    ]
}

/// One stored event sequence with its BSON type. Only an Int64 is a sequence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredSequence {
    Absent,
    Long(i64),
    Other,
}

/// Which reopening wrote a receipt, with the evidence that only this source carries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptSource {
    Idle { numbered: Option<u64> },
    Suspended { event: u64 },
}

/// Rule — The last sequence of a Sandbox is a stored Int64 that is not negative.
#[cfg_attr(verus_keep_ghost, verus_spec(last => ensures reopen_last_sequence_rule(stored, last)))]
pub fn reopen_last_sequence(stored: StoredSequence) -> Option<u64> {
    match stored {
        StoredSequence::Long(value) if value >= 0 => Some(value as u64),
        _ => None,
    }
}

/// Rule — A receipt names the exact Int64 sequence of the event that holds it.
#[cfg_attr(verus_keep_ghost, verus_spec(sequence => ensures reopen_event_sequence_rule(stored, event, sequence)))]
pub fn reopen_event_sequence(stored: StoredSequence, event: u64) -> Option<i64> {
    match stored {
        StoredSequence::Long(value) if value >= 0 && value as u64 == event => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OriginalReader {
    Suspended,
    Idle,
}

/// Rule — A stored suspended receipt is read first, even when the row also holds an idle one or the field is null.
#[cfg_attr(verus_keep_ghost, verus_spec(reader => ensures reopen_original_reader_rule(suspended, reader)))]
pub fn reopen_original_reader<T>(suspended: Option<&T>) -> OriginalReader {
    match suspended {
        Some(_) => OriginalReader::Suspended,
        None => OriginalReader::Idle,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OriginalCheck {
    Complete,
    Later(u64),
    Invalid,
}

/// Rule — A numbered original is complete. An older one is checked against the later event its row points to, and a pointer that is no positive Int64 is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures reopen_original_check_rule(numbered, pointer, check)))]
pub fn reopen_original_check(numbered: Option<u64>, pointer: StoredSequence) -> OriginalCheck {
    if numbered.is_some() {
        return OriginalCheck::Complete;
    }
    match pointer {
        StoredSequence::Absent => OriginalCheck::Complete,
        StoredSequence::Long(value) if value > 0 => OriginalCheck::Later(value as u64),
        _ => OriginalCheck::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HistoryPosition<'a> {
    pub key: &'a str,
    pub expected: u64,
    pub accepted: u64,
}

/// Rule — A later receipt belongs to a fresh key and starts after the original admission.
#[cfg_attr(verus_keep_ghost, verus_spec(later => ensures reopen_history_after_rule(original, observed, later)))]
pub fn reopen_history_after(original: HistoryPosition<'_>, observed: HistoryPosition<'_>) -> bool {
    observed.expected > original.accepted && observed.key != original.key
}

/// Rule — The event behind an idle pointer holds a later idle receipt, never a suspended one.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reopen_later_idle_receipt_rule(original, source, later, allowed)))]
pub fn reopen_later_idle_receipt(
    original: HistoryPosition<'_>,
    source: ReceiptSource,
    later: HistoryPosition<'_>,
) -> bool {
    matches!(source, ReceiptSource::Idle { .. }) && reopen_history_after(original, later)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReplayRoute<'a> {
    Original,
    Latest,
    /// Look the key up between the original and the newest accepted revision.
    Indexed {
        key: &'a str,
        after: u64,
        before: u64,
    },
    NoMatch,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReplayPlan<'a> {
    pub latest_revision: Option<u64>,
    pub route: ReplayRoute<'a>,
}

#[derive(Debug)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InvalidHistoryOrder;

/// Rule — A newest receipt needs an earlier original. Then the key routes to the original, the newest or an indexed receipt between them.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures reopen_replay_plan_rule(original, latest, requested, plan)))]
pub fn reopen_replay_plan<'a>(
    original: Option<HistoryPosition<'_>>,
    latest: Option<HistoryPosition<'_>>,
    requested: Option<&'a str>,
) -> Result<ReplayPlan<'a>, InvalidHistoryOrder> {
    let Some(original) = original else {
        return match latest {
            Some(_) => Err(InvalidHistoryOrder),
            None => Ok(ReplayPlan {
                latest_revision: None,
                route: ReplayRoute::NoMatch,
            }),
        };
    };
    let latest_revision = match latest {
        Some(receipt) => {
            if !reopen_history_after(original, receipt) {
                return Err(InvalidHistoryOrder);
            }
            receipt.accepted
        }
        None => original.accepted,
    };
    let route = match (requested, latest) {
        (None, _) => ReplayRoute::NoMatch,
        (Some(key), _) if key == original.key => ReplayRoute::Original,
        (Some(key), Some(receipt)) if key == receipt.key => ReplayRoute::Latest,
        (Some(key), Some(receipt)) => ReplayRoute::Indexed {
            key,
            after: original.accepted,
            before: receipt.accepted,
        },
        (Some(_), None) => ReplayRoute::NoMatch,
    };
    Ok(ReplayPlan {
        latest_revision: Some(latest_revision),
        route,
    })
}

/// How a matching receipt reaches the caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayRelease<T> {
    Nothing,
    Ready(T),
    AfterPersonalPolicy(T),
}

/// Rule — A suspended receipt is released only after the personal policy was read. An idle one is released at once.
#[cfg_attr(verus_keep_ghost, verus_spec(release => ensures reopen_replay_release_rule(matching, release)))]
pub fn reopen_replay_release<T>(matching: Option<(ReceiptSource, T)>) -> ReplayRelease<T> {
    match matching {
        None => ReplayRelease::Nothing,
        Some((ReceiptSource::Idle { .. }, receipt)) => ReplayRelease::Ready(receipt),
        Some((ReceiptSource::Suspended { .. }, receipt)) => {
            ReplayRelease::AfterPersonalPolicy(receipt)
        }
    }
}

/// Rule — Accept an indexed receipt only for the exact requested key between the original and newest admissions.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reopen_intermediate_receipt_rule(requested, found, original, latest, allowed)))]
pub fn reopen_intermediate_receipt(
    requested: &str,
    found: HistoryPosition<'_>,
    original: u64,
    latest: u64,
) -> bool {
    found.key == requested && found.expected > original && found.accepted < latest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HistoryEvent<'a> {
    pub sandbox: &'a str,
    pub sequence: u64,
    pub appended_at: &'a str,
    pub transition: Option<(&'a str, &'a str)>,
}

/// Rule — The receipt belongs to a real Failed-to-Reviving event inside the original Sandbox history, and a suspended receipt names that event.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reopen_history_event_rule(event, source, sandbox, last_seq, accepted_at, allowed)))]
pub fn reopen_history_event(
    event: HistoryEvent<'_>,
    source: ReceiptSource,
    sandbox: &str,
    last_seq: u64,
    accepted_at: &str,
) -> bool {
    event.sandbox == sandbox
        && event.sequence > 0
        && event.sequence <= last_seq
        && event.appended_at == accepted_at
        && matches!(event.transition, Some((from, to)) if from == "failed" && to == "reviving")
        && match source {
            ReceiptSource::Idle { .. } => true,
            ReceiptSource::Suspended { event: named } => named == event.sequence,
        }
}

/// Rule — The idle event pointer requires its numbered fence. Suspended receipts never carry the idle-only fence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reopen_history_fence_rule(source, event, pointer, admitted, allowed)))]
pub fn reopen_history_fence(
    source: ReceiptSource,
    event: i64,
    pointer: StoredSequence,
    admitted: Option<u64>,
) -> bool {
    match source {
        ReceiptSource::Idle { numbered } => {
            !matches!(pointer, StoredSequence::Long(at) if at == event) || numbered.is_some()
        }
        ReceiptSource::Suspended { .. } => admitted.is_none(),
    }
}

/// Rule — A receipt is confirmed only by a stored receipt that equals it. A missing one confirms nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(exact =>
    requires stored_receipt_answers(stored, expected, equal),
    ensures reopen_event_receipt_exact_rule(stored, expected, equal, exact),
))]
pub fn reopen_event_receipt_exact<'a, T, Equal: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>,
    expected: &'a T,
    equal: Equal,
) -> bool {
    match stored {
        Some(stored) => equal(stored, expected),
        None => false,
    }
}

/// One stored receipt. Its kind names the reopening that wrote it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "mode", rename_all = "snake_case"))]
pub enum Receipt<I, S> {
    Idle(I),
    Suspended(S),
}

/// Rule — The kind of a receipt decides its evidence. An idle one carries only its numbered fence, a suspended one only its event.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    requires receipt_evidence_answers(receipt, numbered, event),
    ensures reopen_receipt_source_rule(receipt, numbered, event, source),
))]
pub fn reopen_receipt_source<I, S>(
    receipt: &Receipt<I, S>,
    numbered: impl FnOnce(&I) -> Option<u64>,
    event: impl FnOnce(&S) -> u64,
) -> ReceiptSource {
    match receipt {
        Receipt::Idle(receipt) => ReceiptSource::Idle {
            numbered: numbered(receipt),
        },
        Receipt::Suspended(receipt) => ReceiptSource::Suspended {
            event: event(receipt),
        },
    }
}

/// Rule — A receipt is released by its own kind and keeps the source of that kind beside it.
#[cfg_attr(verus_keep_ghost, verus_spec(sourced =>
    requires
        receipt_evidence_answers(&receipt, numbered, event),
        receipt_replay_answers(receipt, idle, suspended),
    ensures reopen_sourced_receipt_rule(receipt, numbered, event, idle, suspended, sourced),
))]
pub fn reopen_sourced_receipt<I, S, R>(
    receipt: Receipt<I, S>,
    numbered: impl FnOnce(&I) -> Option<u64>,
    event: impl FnOnce(&S) -> u64,
    idle: impl FnOnce(I) -> R,
    suspended: impl FnOnce(S) -> R,
) -> (ReceiptSource, R) {
    let source = reopen_receipt_source(&receipt, numbered, event);
    let replay = match receipt {
        Receipt::Idle(receipt) => idle(receipt),
        Receipt::Suspended(receipt) => suspended(receipt),
    };
    (source, replay)
}
