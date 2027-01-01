//! Exact lookup and replay decisions for immutable publication receipts.

use crate::agent_log_storage::{
    publication_admission::rules::Fingerprint, rollout_slots::rules::slot_fingerprint_matches,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("writer_reconcile_rules_spec.rs");

/// What a readback found of an attempted publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Outcome<P> {
    Recorded(P),
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptLookup<'a> {
    pub id_field: &'static str,
    pub id: &'a str,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures receipt_lookup_rule(id, snapshot, plan)))]
pub fn receipt_lookup(id: &str, snapshot: bool) -> ReceiptLookup<'_> {
    ReceiptLookup {
        id_field: "_id",
        id,
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures keyed_lookup_rule(id, plan)))]
pub fn keyed_lookup(id: &str) -> ReceiptLookup<'_> {
    receipt_lookup(id, true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures keyed_range_rule(expected, first, last, valid)))]
pub fn keyed_range(expected: i64, first: i64, last: i64) -> bool {
    first == last && expected.checked_add(1) == Some(last)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        keyed_comparison_answers_once(stored, requested, equal),
    ensures keyed_request_rule(stored, requested, expected, actual, equal, valid),
))]
pub fn keyed_request_matches<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored: &'a T,
    requested: &'a T,
    expected: &str,
    actual: &str,
    equal: F,
) -> bool {
    equal(stored, requested) && expected == actual
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures optional_receipt_digest_rule(left, right, valid)))]
pub fn optional_digest_matches(
    left: &Option<Fingerprint<'_>>,
    right: &Option<Fingerprint<'_>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => slot_fingerprint_matches(left, right),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptPosition<'a> {
    pub incarnation: &'a str,
    pub revision: i64,
    pub last: i64,
    pub ordinal: i64,
    pub predecessor: Option<Fingerprint<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiptHead {
    Invalid,
    Current,
    Predecessor(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    receipt_head_rule(agent_revision, receipt_revision, receipt, head, plan),
))]
pub fn receipt_head(
    agent_revision: u64,
    receipt_revision: i64,
    receipt: &ReceiptPosition<'_>,
    head: &ReceiptPosition<'_>,
) -> ReceiptHead {
    let observed_revision = if receipt_revision < 0 {
        (receipt_revision as i128 + 18_446_744_073_709_551_616i128) as u64
    } else {
        receipt_revision as u64
    };
    if head.incarnation != receipt.incarnation
        || agent_revision < observed_revision
        || head.last < receipt.last
        || head.revision < receipt.revision
        || head.ordinal < receipt.ordinal
        || (head.revision == receipt.revision && head.last != receipt.last)
        || (head.ordinal == receipt.ordinal
            && !optional_digest_matches(&head.predecessor, &receipt.predecessor))
    {
        return ReceiptHead::Invalid;
    }
    if receipt.ordinal > 0 {
        ReceiptHead::Predecessor(receipt.ordinal - 1)
    } else {
        ReceiptHead::Current
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SealPosition<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub ordinal: i64,
    pub end: i64,
    pub digest: Fingerprint<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    receipt_predecessor_rule(agent, incarnation, ordinal, expected, prior, seal, valid),
))]
pub fn receipt_predecessor_matches(
    agent: &str,
    incarnation: &str,
    ordinal: i64,
    expected: i64,
    prior: &Option<Fingerprint<'_>>,
    seal: &SealPosition<'_>,
) -> bool {
    seal.agent == agent
        && seal.incarnation == incarnation
        && seal.ordinal == ordinal
        && match prior {
            Some(prior) => slot_fingerprint_matches(prior, &seal.digest) && seal.end <= expected,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AttemptPosition {
    pub revision: i64,
    pub expected: i64,
    pub first: i64,
    pub last: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EntryPosition<'a> {
    pub agent: &'a str,
    pub sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    attempted_receipt_rule(receipt, stored_digest, result_digest, agent, revision, last, logs@, valid),
))]
pub fn attempted_receipt_matches(
    receipt: &AttemptPosition,
    stored_digest: &Fingerprint<'_>,
    result_digest: &Fingerprint<'_>,
    agent: &str,
    revision: u64,
    last: u64,
    logs: &[EntryPosition<'_>],
) -> bool {
    if !slot_fingerprint_matches(stored_digest, result_digest)
        || receipt.revision < 0
        || receipt.revision as u64 != revision
        || receipt.last < 0
        || receipt.last as u64 != last
        || receipt.last as i128 - receipt.expected as i128 != logs.len() as i128
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < offset ==> receipt_entry_rule(agent, receipt.first, i, #[trigger] logs@[i]),
    ))]
    for offset in 0..logs.len() {
        let entry = &logs[offset];
        let sequence = receipt.first as i128 + offset as i128;
        if entry.agent != agent || sequence != entry.sequence as i128 {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedReceipt<'a> {
    pub text: [&'a str; 5],
    pub positions: [i64; 8],
    pub fingerprint: Fingerprint<'a>,
    pub predecessor: Option<Fingerprint<'a>>,
    pub result: Fingerprint<'a>,
    pub agent: Option<Fingerprint<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_receipt_rule(expected, actual, valid)))]
pub fn retained_receipt_matches(
    expected: &RetainedReceipt<'_>,
    actual: &RetainedReceipt<'_>,
) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> (#[trigger] expected.text@[i])@ == actual.text@[i]@,
    ))]
    for index in 0..5 {
        if expected.text[index] != actual.text[index] {
            return false;
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> #[trigger] expected.positions@[i] == actual.positions@[i],
    ))]
    for index in 0..8 {
        if expected.positions[index] != actual.positions[index] {
            return false;
        }
    }
    slot_fingerprint_matches(&expected.fingerprint, &actual.fingerprint)
        && optional_digest_matches(&expected.predecessor, &actual.predecessor)
        && slot_fingerprint_matches(&expected.result, &actual.result)
        && optional_digest_matches(&expected.agent, &actual.agent)
}
