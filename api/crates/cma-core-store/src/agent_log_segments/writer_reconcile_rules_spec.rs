use crate::agent_log_storage::rollout_slots::rules::slot_fingerprint_rule;

verus! {

pub open spec fn receipt_lookup_rule(id: &str, snapshot: bool, plan: ReceiptLookup) -> bool {
    (plan.id_field@, plan.id@, plan.snapshot) == ("_id"@, id@, snapshot)
}

pub open spec fn keyed_lookup_rule(id: &str, plan: ReceiptLookup) -> bool {
    plan.id_field@ == "_id"@ && plan.id@ == id@ && plan.snapshot
}

pub open spec fn keyed_range_rule(expected: i64, first: i64, last: i64, valid: bool) -> bool {
    valid == (first == last && last as int - expected as int == 1)
}

// The stored request and the new one are always compared. The comparison has one answer.
#[verifier::prophetic]
pub open spec fn keyed_comparison_answers_once<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored: &'a T, requested: &'a T, equal: F,
) -> bool {
    forall |one: bool, other: bool|
        #[trigger] equal.ensures((stored, requested), one) && #[trigger] equal.ensures((stored, requested), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn keyed_request_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored: &'a T, requested: &'a T, expected: &str, actual: &str, equal: F, valid: bool,
) -> bool {
    (equal.ensures((stored, requested), false) && !valid)
        || (equal.ensures((stored, requested), true) && valid == (expected@ == actual@))
}

pub open spec fn optional_receipt_digest_rule(
    left: &Option<Fingerprint>, right: &Option<Fingerprint>, valid: bool,
) -> bool {
    valid == match (*left, *right) {
        (None, None) => true,
        (Some(left), Some(right)) => slot_fingerprint_rule(&left, &right, true),
        _ => false,
    }
}

pub open spec fn receipt_revision_word(revision: i64) -> int {
    if revision >= 0 { revision as int } else { revision as int + 18_446_744_073_709_551_616int }
}

pub open spec fn receipt_head_rule(
    agent_revision: u64, receipt_revision: i64, receipt: &ReceiptPosition,
    head: &ReceiptPosition, plan: ReceiptHead,
) -> bool {
    let consistent = {
        &&& head.incarnation@ == receipt.incarnation@
        &&& agent_revision as int >= receipt_revision_word(receipt_revision)
        &&& (head.last >= receipt.last && head.revision >= receipt.revision && head.ordinal >= receipt.ordinal)
        &&& (head.revision == receipt.revision ==> head.last == receipt.last)
        &&& (head.ordinal == receipt.ordinal ==> optional_receipt_digest_rule(&head.predecessor, &receipt.predecessor, true))
    };
    match plan {
        ReceiptHead::Invalid => !consistent,
        ReceiptHead::Current => consistent && receipt.ordinal <= 0,
        ReceiptHead::Predecessor(ordinal) => consistent && receipt.ordinal > 0 && ordinal as int + 1 == receipt.ordinal as int,
    }
}

pub open spec fn receipt_predecessor_rule(
    agent: &str, incarnation: &str, ordinal: i64, expected: i64,
    prior: &Option<Fingerprint>, seal: &SealPosition, valid: bool,
) -> bool {
    valid == (seal.agent@ == agent@ && seal.incarnation@ == incarnation@ && seal.ordinal == ordinal
        && seal.end <= expected && (*prior matches Some(digest) && slot_fingerprint_rule(&digest, &seal.digest, true)))
}

pub open spec fn receipt_entry_rule(agent: &str, first: i64, offset: int, entry: EntryPosition) -> bool {
    entry.agent@ == agent@ && entry.sequence as int == first as int + offset
}

pub open spec fn attempted_receipt_rule(
    receipt: &AttemptPosition, stored_digest: &Fingerprint, result_digest: &Fingerprint,
    agent: &str, revision: u64, last: u64, logs: Seq<EntryPosition>, valid: bool,
) -> bool {
    valid == (slot_fingerprint_rule(stored_digest, result_digest, true)
        && receipt.revision as int == revision as int && receipt.last as int == last as int
        && receipt.last as int - receipt.expected as int == logs.len() as int
        && (forall |i: int| 0 <= i < logs.len() ==> receipt_entry_rule(agent, receipt.first, i, #[trigger] logs[i])))
}

pub open spec fn retained_receipt_rule(expected: &RetainedReceipt, actual: &RetainedReceipt, valid: bool) -> bool {
    valid == ((forall |i: int| 0 <= i < 5 ==> (#[trigger] expected.text@[i])@ == actual.text@[i]@)
        && (forall |i: int| 0 <= i < 8 ==> #[trigger] expected.positions@[i] == actual.positions@[i])
        && slot_fingerprint_rule(&expected.fingerprint, &actual.fingerprint, true)
        && optional_receipt_digest_rule(&expected.predecessor, &actual.predecessor, true)
        && slot_fingerprint_rule(&expected.result, &actual.result, true)
        && optional_receipt_digest_rule(&expected.agent, &actual.agent, true))
}

}
