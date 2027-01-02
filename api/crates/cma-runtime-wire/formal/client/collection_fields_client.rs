use cma_runtime_wire::runtime_ledger_collection::collection_field_proofs::{
    cursor_valid, identifier as collection_identifier, valid_operation,
};
use cma_runtime_wire::runtime_ledger_collection::{
    collection_checks_have_one_answer, collection_checks_rule,
    collection_decision_proofs::{collection_checks_pass, collection_rows_valid},
    collection_row_has_one_answer,
    collection_row_matches, collection_rows_rule,
    one_answer_per_collection_row,
};

verus! {
spec fn refused_collection_text(text: Seq<char>, limit: nat) -> bool {
    let len = encode_utf8(text).len();
    len == 0 || len > limit || exists |index: int| 0 <= index < text.len() && {
        let code = (#[trigger] text[index]) as u32;
        code <= 31 || 127 <= code <= 159
    }
}

pub fn check_collection_operation(value: &str) {
    let valid = valid_operation(value);
    assert(valid == expected_uuid(value.spec_bytes())); // checks collection_operation_rule with check_collection_operation in ledger_hex::ledger_collection_operation_requires_canonical_nonzero_uuid
}

pub fn check_collection_identifier(value: &str) {
    let valid = collection_identifier(value);
    assert(!valid == refused_collection_text(value@, 256)); // checks collection_identifier_rule with check_collection_identifier in ledger_hex::ledger_collection_group_identifiers_keep_wire_grammar
}

pub fn check_collection_cursor(cursor: &Option<String>) {
    let valid = cursor_valid(cursor);
    let ghost refused = cursor is Some && refused_collection_text(cursor->Some_0@, 4096);
    assert(!valid == refused); // checks collection_cursor_rule with check_collection_cursor in ledger_hex::ledger_collection_cursor_keeps_optional_4096_byte_envelope
}

pub fn check_collection_checks(first: bool, next: bool, last: bool) {
    let middle = || -> (value: bool) ensures value == next { next };
    let final_check = || -> (value: bool) ensures value == last { last };
    let accepted = collection_checks_pass(first, middle, final_check);
    assert(accepted == (first && next && last)); // checks collection_checks_rule with check_collection_checks in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

proof fn collection_checks_pass_has_one_answer<N: FnOnce() -> bool, L: FnOnce() -> bool>(
    first: bool, next: N, last: L, a: bool, b: bool,
)
    requires
        collection_checks_have_one_answer(first, next, last),
        collection_checks_rule(first, next, last, a),
        collection_checks_rule(first, next, last, b),
    ensures a == b,
{
}

pub fn check_collection_rows<A, E, G, F: Fn(&A, &E, &G) -> bool>(
    authority: &[A], evidence: &[E], groups: &[G], check: F,
)
    requires one_answer_per_collection_row(authority, evidence, groups, check),
{
    let accepted = collection_rows_valid(authority, evidence, groups, check);
    let ghost mismatched = authority@.len() != groups@.len() || evidence@.len() != groups@.len();
    let ghost refused_row = exists |i: int| 0 <= i < authority@.len()
        && !#[trigger] collection_row_matches(authority, evidence, groups, check, i);
    assert(accepted == (!mismatched && !refused_row)); // checks collection_rows_rule with check_collection_rows in wire_workspace::collection_page_and_evidence_refuse_changed_fields
}

pub fn collection_row_examples() {
    let check = |authority: &bool, evidence: &bool, group: &bool| -> (out: bool)
        ensures out == (*authority && *evidence && *group)
        { *authority && *evidence && *group };
    let empty = collection_rows_valid(&[], &[], &[], check);
    let one = collection_rows_valid(&[true], &[true], &[true], check);
    let several = collection_rows_valid(&[true, true], &[true, true], &[true, true], check);
    let allowed: &[bool] = &[true, true];
    let refused_tail: &[bool] = &[true, false];
    let refused_head: &[bool] = &[false, true];
    let bad_tail = collection_rows_valid(allowed, refused_tail, allowed, check);
    let bad_head = collection_rows_valid(refused_head, allowed, allowed, check);
    let short = collection_rows_valid(allowed, &[true], allowed, check);
    assert(!collection_row_matches(allowed, refused_tail, allowed, check, 1));
    assert(!collection_row_matches(refused_head, allowed, allowed, check, 0));
    assert(empty && one && several && !bad_tail && !bad_head && !short);
}

pub proof fn collection_row_unique_answer<A, E, G, F: Fn(&A, &E, &G) -> bool>(
    authority: &[A], evidence: &[E], groups: &[G], check: F, i: int, first: bool, second: bool,
)
    requires
        one_answer_per_collection_row(authority, evidence, groups, check),
        authority@.len() == evidence@.len(), authority@.len() == groups@.len(),
        0 <= i < authority@.len(),
        check.ensures((&authority@[i], &evidence@[i], &groups@[i]), first),
        check.ensures((&authority@[i], &evidence@[i], &groups@[i]), second),
    ensures first == second,
{
    assert(collection_row_has_one_answer(authority, evidence, groups, check, i));
    assert(collection_row_matches(authority, evidence, groups, check, i)
        == !check.ensures((&authority@[i], &evidence@[i], &groups@[i]), false));
}

proof fn collection_rows_valid_has_one_answer<A, E, G, F: Fn(&A, &E, &G) -> bool>(
    authority: &[A], evidence: &[E], groups: &[G], check: F, first: bool, second: bool,
)
    requires
        one_answer_per_collection_row(authority, evidence, groups, check),
        collection_rows_rule(authority, evidence, groups, check, first),
        collection_rows_rule(authority, evidence, groups, check, second),
    ensures first == second,
{
}
}
