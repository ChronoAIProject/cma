use cma_core_store::agent_log_segments::writer_reconcile::rules::*;
use cma_core_store::agent_log_storage::publication_admission::rules::{DigestKind, Fingerprint};
use vstd::prelude::*;

verus! {

fn digest<'a>(bytes: &'a [u8]) -> (digest: Fingerprint<'a>)
    ensures digest.kind is Generic, digest.bytes@ == bytes@,
{
    Fingerprint { kind: DigestKind::Generic, bytes }
}

struct Gap {
    frames: u64,
}

fn same_gap(left: &Gap, right: &Gap) -> (same: bool)
    ensures same == (left.frames == right.frames),
{
    left.frames == right.frames
}

pub fn exact_lookup_and_keyed_witness(id: &str) {
    let scoped = receipt_lookup(id, true);
    let inherited = receipt_lookup(id, false);
    assert(scoped.id_field@ == "_id"@ && scoped.id@ == id@ && scoped.snapshot && !inherited.snapshot); // checks receipt_lookup_rule with writer_reconcile_client::exact_lookup_and_keyed_witness in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
    let keyed = keyed_lookup(id);
    assert(keyed.id_field@ == "_id"@ && keyed.id@ == id@ && keyed.snapshot); // checks keyed_lookup_rule with writer_reconcile_client::exact_lookup_and_keyed_witness in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
    let one = keyed_range(9, 10, 10);
    let two = keyed_range(9, 10, 11);
    let empty = keyed_range(9, 10, 9);
    assert(one && !two && !empty); // checks keyed_range_rule with writer_reconcile_client::exact_lookup_and_keyed_witness in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
    proof { reveal_strlit("then"); reveal_strlit("now"); }
    let original = Gap { frames: 1 };
    let changed = Gap { frames: 2 };
    let same = keyed_request_matches(&original, &original, "then", "then", same_gap);
    let different = keyed_request_matches(&original, &original, "then", "now", same_gap);
    let wrong_payload = keyed_request_matches(&original, &changed, "then", "then", same_gap);
    assert(same && !different && !wrong_payload); // checks keyed_request_rule with writer_reconcile_client::exact_lookup_and_keyed_witness in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
}

pub fn receipt_head_and_predecessor_are_exact(agent: &str, incarnation: &str) {
    let bytes: &[u8] = &[3u8];
    let same = optional_digest_matches(&Some(digest(bytes)), &Some(digest(bytes)));
    let missing = optional_digest_matches(&Some(digest(bytes)), &None);
    assert(same && !missing); // checks optional_receipt_digest_rule with writer_reconcile_client::receipt_head_and_predecessor_are_exact in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
    let retained = ReceiptPosition { incarnation, revision: 7, last: 15, ordinal: 2, predecessor: Some(digest(bytes)) };
    let advanced = ReceiptPosition { incarnation, revision: 8, last: 16, ordinal: 3, predecessor: None };
    let invalid = ReceiptPosition { incarnation, revision: 7, last: 16, ordinal: 2, predecessor: Some(digest(bytes)) };
    let later = receipt_head(8, 7, &retained, &advanced);
    let wrong = receipt_head(8, 7, &retained, &invalid);
    assert((later matches ReceiptHead::Predecessor(ordinal) && ordinal == 1) && wrong is Invalid); // checks receipt_head_rule with writer_reconcile_client::receipt_head_and_predecessor_are_exact in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
    let seal = SealPosition { agent, incarnation, ordinal: 1, end: 13, digest: digest(bytes) };
    let at_end = receipt_predecessor_matches(agent, incarnation, 1, 13, &retained.predecessor, &seal);
    let beyond = receipt_predecessor_matches(agent, incarnation, 1, 12, &retained.predecessor, &seal);
    assert(at_end && !beyond); // checks receipt_predecessor_rule with writer_reconcile_client::receipt_head_and_predecessor_are_exact in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
}

pub fn attempted_receipt_keeps_original_positions(agent: &str) {
    let bytes: &[u8] = &[3u8];
    let result = digest(bytes);
    let receipt = AttemptPosition { revision: 9, expected: 11, first: 12, last: 13 };
    let entries: &[EntryPosition] = &[EntryPosition { agent, sequence: 12 }, EntryPosition { agent, sequence: 13 }];
    let skipped: &[EntryPosition] = &[EntryPosition { agent, sequence: 12 }, EntryPosition { agent, sequence: 14 }];
    let same = attempted_receipt_matches(&receipt, &result, &result, agent, 9, 13, entries);
    let changed = attempted_receipt_matches(&receipt, &result, &result, agent, 9, 13, skipped);
    assert(same && !changed); // checks attempted_receipt_rule with writer_reconcile_client::attempted_receipt_keeps_original_positions in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
}

pub fn whole_receipt_keeps_agent_digest(id: &str) {
    let bytes: &[u8] = &[3u8];
    let expected = RetainedReceipt { text: [id; 5], positions: [1; 8], fingerprint: digest(bytes), predecessor: None, result: digest(bytes), agent: Some(digest(bytes)) };
    let actual = RetainedReceipt { text: [id; 5], positions: [1; 8], fingerprint: digest(bytes), predecessor: None, result: digest(bytes), agent: None };
    let same = retained_receipt_matches(&expected, &expected);
    let missing = retained_receipt_matches(&expected, &actual);
    assert(same && !missing); // checks retained_receipt_rule with writer_reconcile_client::whole_receipt_keeps_agent_digest in agent_log_strand_c::receipt_reconciliation_keeps_original_witness
}

/// The same stored and new request have one answer.
proof fn a_keyed_request_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored: &'a T, requested: &'a T, expected: &str, actual: &str, equal: F, one: bool, other: bool,
)
    requires
        keyed_comparison_answers_once(stored, requested, equal),
        keyed_request_rule(stored, requested, expected, actual, equal, one),
        keyed_request_rule(stored, requested, expected, actual, equal, other),
    ensures
        one == other,
{
}

}
